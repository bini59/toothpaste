use crate::context_menu::{
    MilestoneMenuContext, TextInputTarget, TicketMenuContext, build_milestone_menu_items,
    build_ticket_menu_items, with_text_input_context_menu,
};
use crate::shell::{DesktopShell, DirectNavRoute, ProjectTab};
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{
    HorizontalScrollRow, PillTone, SegmentedOption, format_relative_time, pill_badge,
    segmented_control, server_color_badge, text_secondary_size,
};
use chrono::Utc;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, hsla,
    prelude::FluentBuilder as _, px, relative, rems,
};
use tp_core::{
    ACTIVE_RUN_STAGES, BoardColumnData, BoardColumnId, BoardItem, BoardMilestoneGroup,
    DONE_KEEP_DAYS, DashboardState, Project, Review, RunActivitySummary, RunStall, RunsActivityMap,
    ServerProfile, StageTone, Ticket, board_hidden_done_link, build_board_project_lanes,
    build_board_snapshot, build_project_board_snapshot, compute_ticket_card_context,
    format_agent_label, format_elapsed_secs, format_relative_seconds, is_overdue, project_label,
    resolve_ticket_project_id, stage_meta, ticket_filter_for_project_all_tickets, verdict_meta,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardConfirmAction {
    Approve(String),
    Drop(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardOverrideKind {
    /// Override AI review verdict (`approve_ticket` with `override_review`).
    ReviewOverride {
        staging_branch: String,
        verdict_label: String,
    },
    /// Ignore failing check gate and send to AI review (`override_checks`).
    CheckIgnore { gate: String },
    /// Approve with check override (`approve_ticket` with `override_checks`).
    CheckOverrideApprove {
        staging_branch: String,
        gate: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardOverrideModal {
    pub ticket_gid: String,
    pub ticket_key: String,
    pub pr_number: Option<i64>,
    pub head_sha: Option<String>,
    pub kind: BoardOverrideKind,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BoardReviewModal {
    pub ticket_key: String,
    pub ticket_name: String,
    pub pr_number: i64,
    pub pr_url: String,
    pub summary: Option<String>,
    pub reviews: Vec<Review>,
    pub loading: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct BoardViewState {
    pub project_filter: Option<String>,
    pub split_by_project: bool,
    pub busy_ticket_gid: Option<String>,
    pub busy_ticket_gids: std::collections::HashSet<String>,
    pub refreshing: bool,
    pub action_error: Option<String>,
    pub action_notice: Option<String>,
    pub confirm_action: Option<BoardConfirmAction>,
    pub replying_ticket_gid: Option<String>,
    pub repo_picker_ticket_gid: Option<String>,
    pub override_modal: Option<BoardOverrideModal>,
    pub review_modal: Option<BoardReviewModal>,
    pub run_activities: RunsActivityMap,
}

impl BoardViewState {
    pub fn is_ticket_busy(&self, gid: &str) -> bool {
        self.busy_ticket_gid.as_deref() == Some(gid) || self.busy_ticket_gids.contains(gid)
    }

    pub fn reset_for_profile_switch(&mut self) {
        self.project_filter = None;
        self.split_by_project = false;
        self.busy_ticket_gid = None;
        self.busy_ticket_gids.clear();
        self.refreshing = false;
        self.action_error = None;
        self.action_notice = None;
        self.confirm_action = None;
        self.replying_ticket_gid = None;
        self.repo_picker_ticket_gid = None;
        self.override_modal = None;
        self.review_modal = None;
        self.run_activities.clear();
    }
}

pub(crate) fn tone_to_pill(tone: StageTone) -> PillTone {
    match tone {
        StageTone::Neutral => PillTone::Neutral,
        StageTone::Primary => PillTone::Primary,
        StageTone::Info => PillTone::Info,
        StageTone::Success => PillTone::Success,
        StageTone::Warning => PillTone::Warning,
        StageTone::Danger => PillTone::Danger,
    }
}

fn column_bar_color(id: BoardColumnId, palette: &TpPalette) -> Hsla {
    match id {
        BoardColumnId::Waiting => palette.grey.s300,
        BoardColumnId::InProgress => palette.primary_scale.s500,
        BoardColumnId::Blocked => palette.danger.s500,
        BoardColumnId::ReviewWait => palette.warning.s500,
        BoardColumnId::Reviewed => palette.success.s500,
        BoardColumnId::DeployWait => palette.info.s300,
        BoardColumnId::Done => palette.grey.s500,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_board_view(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    highlight_key: Option<&str>,
    highlight_gid: Option<&str>,
    reply_input: &Entity<TextareaState>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    render_board_inner(
        shell,
        profile,
        None,
        highlight_key,
        highlight_gid,
        reply_input,
        cx,
    )
}

pub fn render_project_board_view(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    project: &Project,
    reply_input: &Entity<TextareaState>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    render_board_inner(shell, profile, Some(project), None, None, reply_input, cx)
}

#[allow(clippy::too_many_arguments)]
fn render_board_inner(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    scoped_project: Option<&Project>,
    highlight_key: Option<&str>,
    highlight_gid: Option<&str>,
    reply_input: &Entity<TextareaState>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let state = &shell.board_state;

    let header = scoped_project.is_none().then(|| {
        h_flex()
            .w_full()
            .flex_wrap()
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
                            .child("보드"),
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
                        Button::new("board-refresh")
                            .secondary()
                            .icon(IconName::RefreshCw)
                            .loading(state.refreshing)
                            .disabled(state.refreshing)
                            .label("새로고침")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_board_state(cx);
                            })),
                    ),
            )
    });

    let Some(dashboard) = shell.dashboard_state.as_ref() else {
        let (title, detail, is_err) = match &shell.active_status_error {
            Some((tp_core::ProfileConnectionStatus::Unauthorized, msg)) => {
                ("서버 인증이 필요해요".to_string(), msg.clone(), true)
            }
            Some((tp_core::ProfileConnectionStatus::Offline, msg)) => {
                ("서버에 연결할 수 없어요".to_string(), msg.clone(), true)
            }
            _ => (
                "보드 상태를 불러오는 중이에요…".to_string(),
                "활성 서버에 연결되면 실시간 보드 칼럼이 표시돼요.".to_string(),
                false,
            ),
        };
        return v_flex()
            .flex_1()
            .min_h_0()
            .p_6()
            .gap_4()
            .when_some(header, |col, h| col.child(h))
            .when_some(state.action_error.clone(), |col, err| {
                col.child(
                    div()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.danger.s200)
                        .bg(palette.danger.s50)
                        .px_3p5()
                        .py_2p5()
                        .text_size(text_secondary_size())
                        .text_color(palette.danger.s800)
                        .child(err),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .max_w(rems(42.))
                    .gap_2p5()
                    .rounded_xl()
                    .border_1()
                    .border_color(if is_err {
                        palette.danger.s200
                    } else {
                        palette.border
                    })
                    .bg(palette.surface)
                    .p_6()
                    .child(
                        div()
                            .text_base()
                            .font_semibold()
                            .text_color(if is_err {
                                palette.danger.s700
                            } else {
                                palette.text_main
                            })
                            .child(title),
                    )
                    .child(div().text_sm().text_color(palette.text_muted).child(detail)),
            )
            .into_any_element();
    };

    let now = Utc::now();
    let snapshot = match scoped_project {
        Some(project) => build_project_board_snapshot(dashboard, project, now),
        None => build_board_snapshot(dashboard, state.project_filter.as_deref(), now),
    };

    // Project filter chips (global board) or hidden milestone link (project board)
    let mut filter_bar = h_flex().w_full().flex_wrap().items_center().gap_1p5();
    let mut has_filter_bar = false;
    if scoped_project.is_none() {
        has_filter_bar = true;
        filter_bar = filter_bar.child(filter_chip(
            "board-proj-all",
            "모든 프로젝트",
            snapshot.selected_project.is_none(),
            &palette,
            cx.listener(|this, _, _, cx| {
                this.set_board_project_filter(None, cx);
            }),
        ));
        for (idx, proj) in snapshot.projects.iter().enumerate() {
            let proj_name = proj.clone();
            let active = snapshot.selected_project.as_deref() == Some(proj.as_str());
            filter_bar = filter_bar.child(filter_chip(
                ("board-proj", idx),
                proj,
                active,
                &palette,
                cx.listener(move |this, _, _, cx| {
                    this.set_board_project_filter(Some(proj_name.clone()), cx);
                }),
            ));
        }
        filter_bar = filter_bar.child({
            let shell_weak = cx.entity().downgrade();
            segmented_control(
                "board-split-mode",
                &[
                    SegmentedOption::new(false, "통합 보드"),
                    SegmentedOption::new(true, "프로젝트별"),
                ],
                &state.split_by_project,
                &palette,
                move |split, _, _, cx| {
                    let _ = shell_weak.update(cx, |this, cx| {
                        this.board_state.split_by_project = split;
                        cx.notify();
                    });
                },
            )
        });
    }
    if snapshot.summary.hidden_milestone_subtasks > 0 {
        has_filter_bar = true;
        let label = format!(
            "마일스톤 하위작업 {}개 보기",
            snapshot.summary.hidden_milestone_subtasks
        );
        filter_bar = filter_bar.child(
            Button::new("board-hidden-ms")
                .link()
                .small()
                .icon(IconName::Network)
                .label(label)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_route(
                        DirectNavRoute::Milestones {
                            milestone_gid: None,
                        },
                        cx,
                    );
                })),
        );
    }

    // Summary metrics bar
    let summary_bar = render_summary_bar(&snapshot.summary, &snapshot.columns, &palette);

    // Action feedback banners
    let error_banner = state.action_error.as_ref().map(|msg| {
        h_flex()
            .w_full()
            .justify_between()
            .items_center()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(palette.danger.s200)
            .bg(palette.danger.s50)
            .px_3p5()
            .py_2p5()
            .child(
                div()
                    .flex_1()
                    .text_size(text_secondary_size())
                    .text_color(palette.danger.s800)
                    .child(msg.clone()),
            )
            .child(
                Button::new("board-err-dismiss")
                    .ghost()
                    .small()
                    .label("닫기")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.board_state.action_error = None;
                        cx.notify();
                    })),
            )
    });

    let notice_banner = state.action_notice.as_ref().map(|msg| {
        h_flex()
            .w_full()
            .justify_between()
            .items_center()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(palette.success.s200)
            .bg(palette.success.s50)
            .px_3p5()
            .py_2p5()
            .child(
                div()
                    .flex_1()
                    .text_size(text_secondary_size())
                    .text_color(palette.success.s800)
                    .child(msg.clone()),
            )
            .child(
                Button::new("board-notice-dismiss")
                    .ghost()
                    .small()
                    .label("닫기")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.board_state.action_notice = None;
                        cx.notify();
                    })),
            )
    });

    // Horizontal scrolling kanban columns (or project-split lanes) inside the
    // single outer vertical board scroller (matching web `Board.tsx`).
    let board_content: AnyElement = if scoped_project.is_none() && state.split_by_project {
        let lanes = build_board_project_lanes(&snapshot);
        let mut lanes_col = v_flex().w_full().flex_shrink_0().gap_5().pb_4();
        for (lane_idx, lane) in lanes.iter().enumerate() {
            let mut lane_row = HorizontalScrollRow::new(("board-lane-cols", lane_idx))
                .gap(rems(0.875))
                .pb(rems(0.5));
            for (col_idx, col) in lane.columns.iter().enumerate() {
                lane_row = lane_row.child(render_board_column(
                    lane_idx * 100 + col_idx,
                    col,
                    dashboard,
                    &shell.chat_state.projects,
                    None,
                    state,
                    false,
                    highlight_key,
                    highlight_gid,
                    reply_input,
                    now,
                    &theme,
                    cx,
                ));
            }
            lanes_col = lanes_col.child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .px_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_bold()
                                    .text_color(palette.text_main)
                                    .child(lane.project.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(palette.text_muted)
                                    .child(format!("{}개", lane.total_count)),
                            ),
                    )
                    .child(lane_row),
            );
        }
        lanes_col.into_any_element()
    } else {
        let mut columns_row = HorizontalScrollRow::new("board-columns-scroll")
            .gap(rems(0.875))
            .pb(rems(0.75));

        for (col_idx, col) in snapshot.columns.iter().enumerate() {
            columns_row = columns_row.child(render_board_column(
                col_idx,
                col,
                dashboard,
                &shell.chat_state.projects,
                scoped_project,
                state,
                snapshot.selected_project.is_none(),
                highlight_key,
                highlight_gid,
                reply_input,
                now,
                &theme,
                cx,
            ));
        }
        columns_row.into_any_element()
    };

    v_flex()
        .id("board-view-scroll")
        .flex_1()
        .min_h_0()
        .min_w_0()
        .w_full()
        .overflow_y_scrollbar()
        .p_6()
        .gap_4()
        .when_some(header, |col, h| col.child(h))
        .when(has_filter_bar, |col| col.child(filter_bar))
        .child(summary_bar)
        .when_some(error_banner, |col, b| col.child(b))
        .when_some(notice_banner, |col, b| col.child(b))
        .when(!snapshot.has_any_tracked_tickets, |col| {
            let empty_msg = match scoped_project {
                Some(proj) => format!(
                    "'{}' 프로젝트에 추적 중인 티켓이 아직 없어요.",
                    proj.name
                ),
                None => "아직 작업 대기열에 들어온 티켓이 없어요. 프로젝트의 티켓 출처와 작업 태그를 확인하세요.".to_string(),
            };
            col.child(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_5()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child(empty_msg),
            )
        })
        .child(board_content)
        .into_any_element()
}

fn render_summary_bar(
    summary: &tp_core::BoardSummary,
    columns: &[BoardColumnData],
    palette: &TpPalette,
) -> AnyElement {
    let mut bar = h_flex()
        .w_full()
        .h(rems(0.65))
        .rounded_full()
        .bg(palette.grey.s100)
        .overflow_hidden();

    if summary.tracked_total > 0 {
        for col in columns {
            if col.summary_count > 0 {
                let frac = col.summary_count as f32 / summary.tracked_total as f32;
                bar = bar.child(
                    div()
                        .h_full()
                        .w(relative(frac))
                        .bg(column_bar_color(col.id, palette)),
                );
            }
        }
    }

    let mut legend = h_flex().flex_wrap().items_center().gap_x_4().gap_y_1p5();
    legend = legend.child(
        div()
            .text_size(text_secondary_size())
            .font_semibold()
            .text_color(palette.text_main)
            .child(format!("추적 중 {}", summary.tracked_total)),
    );
    for col in columns {
        legend = legend.child(
            h_flex()
                .gap_1p5()
                .items_center()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child(
                    div()
                        .size(rems(0.55))
                        .rounded_full()
                        .bg(column_bar_color(col.id, palette)),
                )
                .child(col.title)
                .child(
                    div()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child(col.summary_count.to_string()),
                ),
        );
    }

    h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_6()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .px_5()
        .py_4()
        .child(
            h_flex()
                .gap_6()
                .flex_shrink_0()
                .child(metric_cell(
                    "가져온 미완료 티켓",
                    summary.incoming_open,
                    palette.text_main,
                    palette,
                ))
                .child(metric_cell(
                    "막힘",
                    summary.blocked,
                    if summary.blocked > 0 {
                        palette.danger.s700
                    } else {
                        palette.text_main
                    },
                    palette,
                ))
                .child(metric_cell(
                    "기한 지남",
                    summary.overdue,
                    if summary.overdue > 0 {
                        palette.warning.s700
                    } else {
                        palette.text_main
                    },
                    palette,
                )),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w(rems(17.))
                .gap_2p5()
                .child(bar)
                .child(legend),
        )
        .into_any_element()
}

fn metric_cell(label: &str, value: usize, value_color: Hsla, palette: &TpPalette) -> AnyElement {
    v_flex()
        .gap_1()
        .child(
            div()
                .text_2xl()
                .font_bold()
                .text_color(value_color)
                .child(value.to_string()),
        )
        .child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child(label.to_string()),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_board_column(
    col_idx: usize,
    col: &BoardColumnData,
    dashboard: &DashboardState,
    projects: &[Project],
    scoped_project: Option<&Project>,
    state: &BoardViewState,
    show_project_badge: bool,
    highlight_key: Option<&str>,
    highlight_gid: Option<&str>,
    reply_input: &Entity<TextareaState>,
    now: chrono::DateTime<Utc>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;

    let mut cards = v_flex().gap_2p5();

    if col.items.is_empty() {
        cards = cards.child(
            div()
                .py_8()
                .text_center()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("없음"),
        );
    } else {
        for (item_idx, item) in col.items.iter().enumerate() {
            let card_id = col_idx * 10_000 + item_idx;
            match item {
                BoardItem::Milestone(group) => {
                    cards = cards.child(render_milestone_card(
                        card_id, group, now, &palette, cx,
                    ));
                }
                BoardItem::Ticket(ticket) => {
                    let highlighted = highlight_gid.is_some_and(|g| ticket.gid == g)
                        || highlight_key.is_some_and(|k| ticket.key.eq_ignore_ascii_case(k));
                    cards = cards.child(render_ticket_card(
                        card_id,
                        ticket,
                        dashboard,
                        projects,
                        state,
                        show_project_badge,
                        highlighted,
                        reply_input,
                        now,
                        theme,
                        cx,
                    ));
                }
            }
        }
    }

    if let Some(link) = board_hidden_done_link(col, scoped_project) {
        let target_project_id = link.project_id;
        cards = cards.child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .px_1()
                .pt_1()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child(link.summary_text)
                .child("·")
                .child(
                    div()
                        .id(("board-hidden-done-tickets", col_idx))
                        .cursor_pointer()
                        .font_medium()
                        .text_color(palette.primary)
                        .hover(|s| s.text_color(palette.primary_scale.s700).underline())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.tickets_state.filter =
                                ticket_filter_for_project_all_tickets(&this.tickets_state.filter);
                            this.tickets_search_input
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            this.open_project(
                                target_project_id.clone(),
                                ProjectTab::Tickets,
                                None,
                                cx,
                            );
                        }))
                        .child(link.link_label),
                ),
        );
    } else if col.hidden_done_count > 0 {
        cards = cards.child(
            div()
                .px_1()
                .pt_1()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child(format!(
                    "{DONE_KEEP_DAYS}일 지난 완료 {}개 숨김",
                    col.hidden_done_count
                )),
        );
    }

    v_flex()
        .w(rems(20.0))
        .flex_shrink_0()
        .rounded_xl()
        .bg(palette.grey.s100)
        .p_3p5()
        .gap_3()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .px_1()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .size(rems(0.55))
                                .rounded_full()
                                .bg(column_bar_color(col.id, &palette)),
                        )
                        .child(
                            div()
                                .text_base()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(col.title),
                        ),
                )
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .font_semibold()
                        .text_color(palette.text_muted)
                        .child(col.items.len().to_string()),
                ),
        )
        .child(cards)
        .into_any_element()
}

fn render_milestone_card(
    card_id: usize,
    group: &BoardMilestoneGroup,
    now: chrono::DateTime<Utc>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let (stage_label, stage_tone) = stage_meta(&group.stage);
    let overdue = is_overdue(group.due_on.as_deref(), now);
    let parent_gid = group.parent_gid.clone();

    let mut top_row = h_flex().w_full().min_w_0().flex_wrap().items_center().gap_1p5();
    let key_tooltip = group.key.clone();
    if let Some(ext_url) = group.url.clone() {
        let key_text = group.key.clone();
        top_row = top_row.child(
            div()
                .id(("ms-key-link", card_id))
                .cursor_pointer()
                .min_w_0()
                .max_w_full()
                .truncate()
                .text_size(text_secondary_size())
                .font_semibold()
                .text_color(palette.primary)
                .tooltip(move |window, cx| Tooltip::new(key_tooltip.clone()).build(window, cx))
                .on_click(move |_, _, cx| {
                    cx.open_url(&ext_url);
                })
                .child(key_text),
        );
    } else {
        top_row = top_row.child(
            div()
                .id(("ms-key-text", card_id))
                .min_w_0()
                .max_w_full()
                .truncate()
                .text_size(text_secondary_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .tooltip(move |window, cx| Tooltip::new(key_tooltip.clone()).build(window, cx))
                .child(group.key.clone()),
        );
    }
    top_row = top_row.child(pill_badge(
        stage_label,
        tone_to_pill(stage_tone),
        palette,
        None,
    ));
    if let Some(due) = &group.due_on {
        top_row = top_row.child(
            div()
                .text_size(text_secondary_size())
                .text_color(if overdue {
                    palette.danger.s700
                } else {
                    palette.text_muted
                })
                .child(due.clone()),
        );
    }

    let mut badges_row = h_flex().flex_wrap().items_center().gap_1p5();
    for badge in &group.repo_badges {
        badges_row = badges_row.child(pill_badge(
            badge.label.clone(),
            PillTone::Neutral,
            palette,
            None,
        ));
    }

    let parent_gid_menu = group.parent_gid.clone();
    v_flex()
        .w_full()
        .min_w_0()
        .gap_2p5()
        .rounded_xl()
        .border_1()
        .border_color(if group.stage == "ms_hold" {
            palette.warning.s300
        } else {
            palette.primary_scale.s200
        })
        .bg(palette.surface)
        .p_4()
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                if let Some(dashboard) = this.dashboard_state.as_ref()
                    && let Some(milestone) = tp_core::find_milestone(dashboard, &parent_gid_menu)
                {
                    let action_busy = this.milestones_state.done_busy_gid.as_deref()
                        == Some(milestone.gid.as_str());
                    let menu_ctx = MilestoneMenuContext::from_milestone(
                        &milestone,
                        dashboard,
                        action_busy,
                        false,
                    );
                    this.open_context_menu(
                        ev.position,
                        build_milestone_menu_items(&menu_ctx),
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }
            }),
        )
        .child(top_row)
        .child(
            div()
                .text_sm()
                .font_semibold()
                .text_color(palette.text_main)
                .child(group.title.clone()),
        )
        .when(!group.repo_badges.is_empty(), |col| col.child(badges_row))
        .child({
            let btn = if group.stage == "ms_hold" {
                Button::new(("ms-open-detail", card_id)).primary()
            } else {
                Button::new(("ms-open-detail", card_id)).secondary()
            };
            btn
                .w_full()
                .icon(IconName::Network)
                .label("마일스톤 열기")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_route(
                        DirectNavRoute::Milestones {
                            milestone_gid: Some(parent_gid.clone()),
                        },
                        cx,
                    );
                }))
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_ticket_card(
    card_id: usize,
    ticket: &Ticket,
    dashboard: &DashboardState,
    projects: &[Project],
    state: &BoardViewState,
    show_project_badge: bool,
    highlighted: bool,
    reply_input: &Entity<TextareaState>,
    now: chrono::DateTime<Utc>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let ctx = compute_ticket_card_context(dashboard, ticket);
    let (stage_label, stage_tone) = stage_meta(&ticket.stage);
    let overdue = is_overdue(ticket.due_on.as_deref(), now);
    let is_busy = state.is_ticket_busy(&ticket.gid);

    let mut top_row = h_flex().w_full().min_w_0().flex_wrap().items_center().gap_1p5();
    let key_tooltip = ticket.key.clone();
    if !ticket.url.trim().is_empty() {
        let ticket_url = ticket.url.clone();
        top_row = top_row.child(
            div()
                .id(("ticket-key-link", card_id))
                .cursor_pointer()
                .min_w_0()
                .max_w_full()
                .truncate()
                .text_size(text_secondary_size())
                .font_semibold()
                .text_color(palette.primary)
                .tooltip(move |window, cx| Tooltip::new(key_tooltip.clone()).build(window, cx))
                .on_click(move |_, _, cx| {
                    cx.open_url(&ticket_url);
                })
                .child(ticket.key.clone()),
        );
    } else {
        top_row = top_row.child(
            div()
                .id(("ticket-key-text", card_id))
                .min_w_0()
                .max_w_full()
                .truncate()
                .text_size(text_secondary_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .tooltip(move |window, cx| Tooltip::new(key_tooltip.clone()).build(window, cx))
                .child(ticket.key.clone()),
        );
    }
    top_row = top_row.child(pill_badge(
        stage_label,
        tone_to_pill(stage_tone),
        &palette,
        None,
    ));
    if ctx.is_paused {
        top_row = top_row.child(pill_badge("일시정지됨", PillTone::Warning, &palette, None));
    }
    if let Some(due) = &ticket.due_on {
        top_row = top_row.child(
            div()
                .text_size(text_secondary_size())
                .text_color(if overdue {
                    palette.danger.s700
                } else {
                    palette.text_muted
                })
                .child(due.clone()),
        );
    }
    if show_project_badge
        && ticket
            .project_name
            .as_deref()
            .is_some_and(|s| !s.is_empty())
    {
        top_row = top_row.child(pill_badge(
            project_label(ticket.project_name.as_deref()),
            PillTone::Neutral,
            &palette,
            None,
        ));
    }

    let pr_row = ctx.latest_pr.as_ref().map(|pr| {
        let pr_url = pr.url.clone();
        let state_tone = if pr.state.eq_ignore_ascii_case("MERGED") {
            PillTone::Success
        } else if pr.state.eq_ignore_ascii_case("OPEN") {
            PillTone::Info
        } else {
            PillTone::Neutral
        };
        let mut row = h_flex().flex_wrap().items_center().gap_1p5();
        row = row
            .child(
                div()
                    .id(("ticket-pr-link", card_id))
                    .cursor_pointer()
                    .text_size(text_secondary_size())
                    .font_medium()
                    .text_color(palette.primary)
                    .on_click(move |_, _, cx| {
                        cx.open_url(&pr_url);
                    })
                    .child(format!("PR #{}", pr.number)),
            )
            .child(pill_badge(
                pr.state.to_ascii_lowercase(),
                state_tone,
                &palette,
                None,
            ));
        if pr.is_draft != 0 {
            row = row.child(pill_badge("draft", PillTone::Neutral, &palette, None));
        }
        if let Some(verdict) = pr.head_ai_verdict.as_deref()
            && let Some((v_label, v_tone)) = verdict_meta(verdict)
        {
            row = row.child(pill_badge(v_label, tone_to_pill(v_tone), &palette, None));
        }
        if ctx.conflict {
            row = row.child(pill_badge(
                format!("{} 충돌", pr.base.as_deref().unwrap_or("base")),
                PillTone::Danger,
                &palette,
                None,
            ));
        }
        if let Some(checks) = &pr.checks
            && !checks.state.is_empty()
        {
            let chk_tone = match checks.state.as_str() {
                "pass" => PillTone::Success,
                "fail" | "error" => PillTone::Danger,
                "running" | "pending" => PillTone::Warning,
                _ => PillTone::Neutral,
            };
            row = row.child(pill_badge(
                format!("check: {}", checks.state),
                chk_tone,
                &palette,
                None,
            ));
        }

        let review_summary = pr
            .latest_review_summary
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let has_review_info =
            review_summary.is_some() || pr.head_ai_verdict.is_some() || pr.head_verdict.is_some();
        let pr_url_review = pr.url.clone();
        let pr_num_review = pr.number;
        let t_key_review = ticket.key.clone();
        let t_name_review = ticket.name.clone();
        let summary_for_modal = review_summary.clone();

        v_flex()
            .gap_1()
            .child(row)
            .when_some(review_summary, |col, summary| {
                col.child(
                    div()
                        .rounded_md()
                        .bg(palette.grey.s50)
                        .px_2()
                        .py_1()
                        .text_size(rems(0.72))
                        .text_color(palette.text_muted)
                        .truncate()
                        .child(summary),
                )
            })
            .when(has_review_info, |col| {
                col.child(
                    div()
                        .id(("ticket-review-detail", card_id))
                        .cursor_pointer()
                        .text_size(rems(0.72))
                        .font_medium()
                        .text_color(palette.primary)
                        .hover(|s| s.underline())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_board_review_modal(
                                t_key_review.clone(),
                                t_name_review.clone(),
                                pr_num_review,
                                pr_url_review.clone(),
                                summary_for_modal.clone(),
                                cx,
                            );
                        }))
                        .child("리뷰 상세 보기"),
                )
            })
    });

    let is_active_run = ACTIVE_RUN_STAGES.contains(&ticket.stage.as_str());
    let latest_run = dashboard
        .runs
        .iter()
        .filter(|r| r.ticket_gid == ticket.gid)
        .max_by_key(|r| r.id);
    let stall_warning_box = is_active_run
        .then(|| latest_run.and_then(|r| r.stall.as_ref()))
        .flatten()
        .map(|stall: &RunStall| {
            let label = if stall.reason.trim().is_empty() {
                "정체 의심".to_string()
            } else {
                format!("정체 의심 · {}", stall.reason)
            };
            v_flex()
                .rounded_lg()
                .border_1()
                .border_color(palette.warning.s200)
                .bg(palette.warning.s50)
                .px_2p5()
                .py_2()
                .gap_1()
                .child(pill_badge(label, PillTone::Warning, &palette, None))
                .when(!stall.detail.trim().is_empty(), |col| {
                    col.child(
                        div()
                            .truncate()
                            .text_size(rems(0.7))
                            .text_color(palette.warning.s800)
                            .child(stall.detail.clone()),
                    )
                })
        });
    let activity_summary: Option<&RunActivitySummary> = is_active_run
        .then(|| latest_run.and_then(|r| state.run_activities.get(&r.id.to_string())))
        .flatten();
    let active_run_box = is_active_run.then(|| {
        let now_sec = now.timestamp() as f64;
        let agent_label = activity_summary.map(|a| {
            format_agent_label(
                Some(a.agent.as_str()).filter(|s| !s.is_empty()),
                a.model.as_deref(),
            )
        });
        let elapsed = activity_summary
            .and_then(|a| a.started_at)
            .map(|s| format_elapsed_secs(Some(s), now_sec))
            .filter(|s| !s.is_empty());
        let last_activity =
            activity_summary.map(|a| format_relative_seconds(a.last_event_at, now_sec));
        let tool_count = activity_summary.map(|a| a.tool_count).unwrap_or(0);
        let current_tool = activity_summary.and_then(|a| a.current_tool.as_ref());

        v_flex()
            .rounded_lg()
            .border_1()
            .border_color(palette.info.s200)
            .bg(palette.info.s50)
            .px_2p5()
            .py_2()
            .gap_1()
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .text_size(rems(0.7))
                    .text_color(palette.info.s800)
                    .child(
                        div()
                            .font_semibold()
                            .child(agent_label.unwrap_or_else(|| "에이전트 실행 중".to_string())),
                    )
                    .when_some(elapsed, |row, e| row.child(format!("· {e}")))
                    .when_some(last_activity, |row, l| row.child(format!("· 최근 {l}")))
                    .when(activity_summary.is_some(), |row| {
                        row.child(format!("· {tool_count} tool calls"))
                    }),
            )
            .when_some(current_tool, |col, tool| {
                let text = if tool.summary.trim().is_empty() {
                    format!("실행 중: {}", tool.name)
                } else {
                    format!("실행 중: {} — {}", tool.name, tool.summary)
                };
                col.child(
                    div()
                        .truncate()
                        .text_size(rems(0.7))
                        .text_color(palette.text_muted)
                        .child(text),
                )
            })
    });

    let block_reason_box = (ctx.is_blocked && ctx.block_reason.is_some()).then(|| {
        let (border_c, bg_c, text_c) = if ctx.is_paused {
            (palette.warning.s200, palette.warning.s50, palette.warning.s800)
        } else {
            (palette.danger.s200, palette.danger.s50, palette.danger.s800)
        };
        div()
            .rounded_lg()
            .border_1()
            .border_color(border_c)
            .bg(bg_c)
            .px_3()
            .py_2()
            .text_size(text_secondary_size())
            .text_color(text_c)
            .child(ctx.block_reason.clone().unwrap_or_default())
    });

    // Build actions area
    let mut actions = v_flex().gap_2().pt_1();

    // 1. Repo selector (`assign`)
    if !ctx.repo_options.is_empty() {
        let picker_open = state.repo_picker_ticket_gid.as_deref() == Some(ticket.gid.as_str());
        let gid_toggle = ticket.gid.clone();
        let label = if ticket.stage == "needs_repo" {
            "레포 선택…"
        } else {
            "레포 지정…"
        };
        actions = actions.child(
            Button::new(("ticket-repo-toggle", card_id))
                .secondary()
                .w_full()
                .disabled(is_busy)
                .label(if picker_open {
                    "레포 목록 닫기"
                } else {
                    label
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_board_repo_picker(&gid_toggle, cx);
                })),
        );
        if picker_open {
            let mut list = v_flex()
                .gap_1()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .p_2();
            for (opt_idx, opt) in ctx.repo_options.iter().enumerate() {
                let gid_assign = ticket.gid.clone();
                let repo_val = opt.value.clone();
                list = list.child(
                    Button::new(("ticket-repo-opt", card_id * 100 + opt_idx))
                        .ghost()
                        .small()
                        .w_full()
                        .disabled(is_busy)
                        .label(opt.label.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.assign_board_ticket_repo(&gid_assign, &repo_val, cx);
                        })),
                );
            }
            actions = actions.child(list);
        }
    }

    // 2. Staging merge approve / cancel
    if ctx.can_approve
        && let Some(stg) = ctx.staging_branch.clone()
    {
        let confirming = matches!(
            &state.confirm_action,
            Some(BoardConfirmAction::Approve(gid)) if gid == &ticket.gid
        );
        if confirming {
            let gid_ok = ticket.gid.clone();
            actions = actions.child(
                v_flex()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.primary_scale.s200)
                    .bg(palette.primary_scale.s50)
                    .p_2p5()
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_main)
                            .child(format!("{stg} 브랜치로 머지 승인할까요?")),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new(("ticket-approve-confirm", card_id))
                                    .primary()
                                    .flex_1()
                                    .loading(is_busy)
                                    .disabled(is_busy)
                                    .label("머지 승인")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.approve_board_ticket(&gid_ok, false, cx);
                                    })),
                            )
                            .child(
                                Button::new(("ticket-approve-cancel-dlg", card_id))
                                    .secondary()
                                    .label("취소")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.board_state.confirm_action = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        } else {
            let gid_ask = ticket.gid.clone();
            actions = actions.child(
                Button::new(("ticket-approve", card_id))
                    .primary()
                    .w_full()
                    .disabled(is_busy)
                    .icon(IconName::Check)
                    .label(format!("{stg} 머지 승인"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.board_state.confirm_action =
                            Some(BoardConfirmAction::Approve(gid_ask.clone()));
                        cx.notify();
                    })),
            );
        }
    } else if ctx.can_cancel_approve {
        let gid_cancel = ticket.gid.clone();
        actions = actions.child(
            Button::new(("ticket-approve-cancel", card_id))
                .secondary()
                .w_full()
                .loading(is_busy)
                .disabled(is_busy)
                .label("staging 머지 승인 취소")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.approve_board_ticket(&gid_cancel, true, cx);
                })),
        );
    } else if ctx.can_approve_with_check_override
        && let Some(stg) = ctx.staging_branch.clone()
        && let Some(gate) = ctx.check_gate.clone()
    {
        let gid_ov = ticket.gid.clone();
        let key_ov = ticket.key.clone();
        let pr_num = ctx.latest_pr.as_ref().map(|p| p.number);
        let head_sha = ctx.latest_pr.as_ref().and_then(|p| p.head_sha.clone());
        actions = actions.child(
            Button::new(("ticket-check-override-approve", card_id))
                .secondary()
                .w_full()
                .disabled(is_busy)
                .label("사유 적고 예외 승인…")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_board_override_modal(
                        BoardOverrideModal {
                            ticket_gid: gid_ov.clone(),
                            ticket_key: key_ov.clone(),
                            pr_number: pr_num,
                            head_sha: head_sha.clone(),
                            kind: BoardOverrideKind::CheckOverrideApprove {
                                staging_branch: stg.clone(),
                                gate: gate.clone(),
                            },
                            error: None,
                        },
                        window,
                        cx,
                    );
                })),
        );
    }

    // 2b. Override AI review verdict ("사유 적고 승인…")
    if ctx.can_approve_with_review_override
        && let Some(stg) = ctx.staging_branch.clone()
    {
        let verdict_label = ctx
            .latest_pr
            .as_ref()
            .and_then(|p| p.head_ai_verdict.as_deref())
            .and_then(verdict_meta)
            .map(|(l, _)| l.to_string())
            .unwrap_or_else(|| "수정 필요".to_string());
        let gid_ov = ticket.gid.clone();
        let key_ov = ticket.key.clone();
        let pr_num = ctx.latest_pr.as_ref().map(|p| p.number);
        let head_sha = ctx.latest_pr.as_ref().and_then(|p| p.head_sha.clone());
        actions = actions.child(
            Button::new(("ticket-review-override", card_id))
                .secondary()
                .w_full()
                .disabled(is_busy)
                .label("사유 적고 승인…")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_board_override_modal(
                        BoardOverrideModal {
                            ticket_gid: gid_ov.clone(),
                            ticket_key: key_ov.clone(),
                            pr_number: pr_num,
                            head_sha: head_sha.clone(),
                            kind: BoardOverrideKind::ReviewOverride {
                                staging_branch: stg.clone(),
                                verdict_label: verdict_label.clone(),
                            },
                            error: None,
                        },
                        window,
                        cx,
                    );
                })),
        );
    }

    // 2c. Ignore failing check gate ("사유 적고 검사 무시…")
    if ctx.can_ignore_checks
        && let Some(gate) = ctx.check_gate.clone()
    {
        let gid_ov = ticket.gid.clone();
        let key_ov = ticket.key.clone();
        let pr_num = ctx.latest_pr.as_ref().map(|p| p.number);
        let head_sha = ctx.latest_pr.as_ref().and_then(|p| p.head_sha.clone());
        actions = actions.child(
            Button::new(("ticket-check-ignore", card_id))
                .secondary()
                .w_full()
                .disabled(is_busy)
                .label("사유 적고 검사 무시…")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_board_override_modal(
                        BoardOverrideModal {
                            ticket_gid: gid_ov.clone(),
                            ticket_key: key_ov.clone(),
                            pr_number: pr_num,
                            head_sha: head_sha.clone(),
                            kind: BoardOverrideKind::CheckIgnore { gate: gate.clone() },
                            error: None,
                        },
                        window,
                        cx,
                    );
                })),
        );
    }

    // 2d. Quick intervention actions (resume paused / pause active) + detail/intervention link
    if ctx.can_resume {
        let gid_resume = ticket.gid.clone();
        actions = actions.child(
            Button::new(("ticket-resume", card_id))
                .primary()
                .w_full()
                .loading(is_busy)
                .disabled(is_busy)
                .label("이어서 실행")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.resume_board_ticket(&gid_resume, cx);
                })),
        );
    }

    if ctx.can_pause {
        let gid_pause = ticket.gid.clone();
        let has_stall = latest_run.and_then(|r| r.stall.as_ref()).is_some();
        let btn = if has_stall {
            Button::new(("ticket-pause", card_id)).primary()
        } else {
            Button::new(("ticket-pause", card_id)).secondary()
        };
        actions = actions.child(
            btn.w_full()
                .loading(is_busy)
                .disabled(is_busy)
                .label("일시정지")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pause_board_ticket(&gid_pause, cx);
                })),
        );
    }

    if ctx.is_blocked || is_active_run {
        let pid_hist = resolve_ticket_project_id(dashboard, projects, ticket);
        let gid_hist = ticket.gid.clone();
        let label = if is_active_run || ctx.is_paused {
            "상세 / 개입 열기"
        } else {
            "막힘 이력 · 답장 열기"
        };
        let btn = if is_active_run || ctx.is_paused {
            Button::new(("ticket-open-blocked-timeline", card_id)).secondary()
        } else {
            Button::new(("ticket-open-blocked-timeline", card_id)).primary()
        };
        actions = actions.child(btn.w_full().label(label).on_click(cx.listener(
            move |this, _, _, cx| {
                this.open_blocked_ticket(pid_hist.clone(), gid_hist.clone(), cx);
            },
        )));
    }

    // 3. Blocked reply input / cancel reply (paused tickets use 이어서 실행 / 상세·개입 열기)
    if ctx.can_reply && !ctx.is_paused {
        let replying = state.replying_ticket_gid.as_deref() == Some(ticket.gid.as_str());
        if replying {
            let gid_send = ticket.gid.clone();
            actions = actions.child(
                v_flex()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.grey.s50)
                    .p_2p5()
                    .child(with_text_input_context_menu(
                        TextInputTarget::BoardReply,
                        Textarea::new(reply_input).h(rems(5.)),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new(("ticket-reply-send", card_id))
                                    .primary()
                                    .flex_1()
                                    .loading(is_busy)
                                    .disabled(is_busy)
                                    .label("답장하고 재실행")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.submit_board_reply(&gid_send, window, cx);
                                    })),
                            )
                            .child(
                                Button::new(("ticket-reply-close", card_id))
                                    .secondary()
                                    .label("닫기")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.board_state.replying_ticket_gid = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        } else {
            let gid_open = ticket.gid.clone();
            actions = actions.child(
                Button::new(("ticket-reply-open", card_id))
                    .primary()
                    .w_full()
                    .disabled(is_busy)
                    .label("막힘 답장 입력")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_board_reply(&gid_open, window, cx);
                    })),
            );
        }
    } else if ctx.can_cancel_reply {
        let gid_cancel_reply = ticket.gid.clone();
        actions = actions
            .child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child("답장 보냄 · 재실행 대기"),
            )
            .child(
                Button::new(("ticket-reply-cancel", card_id))
                    .secondary()
                    .w_full()
                    .loading(is_busy)
                    .disabled(is_busy)
                    .label("답장 취소")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.cancel_board_reply(&gid_cancel_reply, cx);
                    })),
            );
    }

    // 4. Skip / Unskip
    if ctx.can_skip {
        let gid_skip = ticket.gid.clone();
        actions = actions.child(
            Button::new(("ticket-skip", card_id))
                .secondary()
                .w_full()
                .loading(is_busy)
                .disabled(is_busy)
                .label("건너뛰기")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.skip_board_ticket(&gid_skip, true, cx);
                })),
        );
    } else if ctx.can_unskip {
        let gid_unskip = ticket.gid.clone();
        actions = actions.child(
            Button::new(("ticket-unskip", card_id))
                .secondary()
                .w_full()
                .loading(is_busy)
                .disabled(is_busy)
                .label("다시 대기열로")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.skip_board_ticket(&gid_unskip, false, cx);
                })),
        );
    }

    // 5. Drop (with inline confirmation)
    if ctx.can_drop {
        let confirming_drop = matches!(
            &state.confirm_action,
            Some(BoardConfirmAction::Drop(gid)) if gid == &ticket.gid
        );
        if confirming_drop {
            let gid_drop = ticket.gid.clone();
            actions = actions.child(
                v_flex()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.danger.s200)
                    .bg(palette.danger.s50)
                    .p_2p5()
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.danger.s800)
                            .child("이 작업을 그만두고 건너뜀으로 옮길까요?"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new(("ticket-drop-confirm", card_id))
                                    .danger()
                                    .flex_1()
                                    .loading(is_busy)
                                    .disabled(is_busy)
                                    .label("그만두기")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.drop_board_ticket(&gid_drop, cx);
                                    })),
                            )
                            .child(
                                Button::new(("ticket-drop-cancel", card_id))
                                    .secondary()
                                    .label("취소")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.board_state.confirm_action = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        } else {
            let gid_ask_drop = ticket.gid.clone();
            actions = actions.child(
                Button::new(("ticket-drop", card_id))
                    .secondary()
                    .w_full()
                    .disabled(is_busy)
                    .label("그만두기")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.board_state.confirm_action =
                            Some(BoardConfirmAction::Drop(gid_ask_drop.clone()));
                        cx.notify();
                    })),
            );
        }
    }

    // 6. Open native settings when ticket needs staging / project mapping
    if ctx.web_hash == "#settings" {
        let target_project_id = resolve_ticket_project_id(dashboard, projects, ticket);
        actions = actions.child(
            Button::new(("ticket-open-settings", card_id))
                .ghost()
                .small()
                .w_full()
                .icon(IconName::Settings)
                .label("설정 열기")
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(pid) = target_project_id.clone() {
                        this.open_project_settings_tab(pid, cx);
                    } else {
                        this.open_settings(cx);
                    }
                })),
        );
    }

    let ticket_menu_ctx = TicketMenuContext::from_ticket(
        ticket,
        &ctx,
        resolve_ticket_project_id(dashboard, projects, ticket),
        is_busy,
    );

    v_flex()
        .w_full()
        .min_w_0()
        .gap_2p5()
        .rounded_xl()
        .border_1()
        .border_color(if highlighted {
            palette.primary
        } else {
            palette.border
        })
        .bg(palette.surface)
        .p_4()
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                this.open_context_menu(
                    ev.position,
                    build_ticket_menu_items(&ticket_menu_ctx),
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .child(top_row)
        .child(
            div()
                .text_sm()
                .font_semibold()
                .text_color(palette.text_main)
                .child(ticket.name.clone()),
        )
        .when_some(pr_row, |col, row| col.child(row))
        .when_some(stall_warning_box, |col, b| col.child(b))
        .when_some(active_run_box, |col, b| col.child(b))
        .when_some(block_reason_box, |col, b| col.child(b))
        .child(actions)
        .into_any_element()
}

pub(crate) fn filter_chip(
    id: impl Into<gpui_kit::ElementId>,
    label: &str,
    active: bool,
    palette: &TpPalette,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    div()
        .id(id.into())
        .cursor_pointer()
        .rounded_full()
        .border_1()
        .border_color(if active {
            palette.primary
        } else {
            palette.border
        })
        .bg(if active {
            palette.primary_scale.s100
        } else {
            palette.surface
        })
        .text_color(if active {
            palette.primary_scale.s800
        } else {
            palette.text_muted
        })
        .px_3()
        .py_1p5()
        .text_size(text_secondary_size())
        .font_semibold()
        .on_click(on_click)
        .child(label.to_string())
        .into_any_element()
}

pub fn render_board_override_modal(
    modal: &BoardOverrideModal,
    reason_input: &Entity<TextareaState>,
    busy: bool,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let short_sha = modal
        .head_sha
        .as_deref()
        .map(|s| s.chars().take(7).collect::<String>())
        .unwrap_or_else(|| "HEAD".to_string());
    let pr_label = modal
        .pr_number
        .map(|n| format!("PR #{n}"))
        .unwrap_or_else(|| modal.ticket_key.clone());

    let (title, badge_text, description, confirm_label) = match &modal.kind {
        BoardOverrideKind::ReviewOverride {
            staging_branch,
            verdict_label,
        } => (
            format!("{} 사유 적고 승인", modal.ticket_key),
            format!("AI 판정: {verdict_label}"),
            format!(
                "{pr_label}을 {staging_branch}에 예외 승인할까요? 이 커밋({short_sha})에만 적용되고 PR 코멘트에도 남겨요."
            ),
            "예외 승인",
        ),
        BoardOverrideKind::CheckIgnore { gate } => (
            format!("{} 사유 적고 검사 무시", modal.ticket_key),
            format!("검사 게이트: {gate}"),
            format!(
                "이 커밋({short_sha})을 에이전트에게 돌려보내지 않고 AI 리뷰로 넘길까요? 머지는 AI '괜찮음' 판정 뒤 승인 버튼으로 해요."
            ),
            "검사 무시",
        ),
        BoardOverrideKind::CheckOverrideApprove {
            staging_branch,
            gate,
        } => (
            format!("{} 사유 적고 예외 승인", modal.ticket_key),
            format!("검사 게이트: {gate}"),
            format!(
                "{pr_label}의 검사 게이트를 무시하고 {staging_branch}에 머지 승인할까요? 이 커밋({short_sha})에만 적용돼요."
            ),
            "예외 승인",
        ),
    };

    let card = v_flex()
        .id("board-override-modal-card")
        .w(rems(32.0))
        .max_w(px(560.0))
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .shadow_xl()
        .p_5()
        .gap_3()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_base()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child(title),
                )
                .child(pill_badge(badge_text, PillTone::Warning, palette, None)),
        )
        .child(
            div()
                .text_xs()
                .text_color(palette.text_muted)
                .child(description),
        )
        .child(with_text_input_context_menu(
            TextInputTarget::BoardOverride,
            Textarea::new(reason_input).h(rems(5.5)),
            cx,
        ))
        .when_some(modal.error.clone(), |col, err| {
            col.child(
                div()
                    .text_xs()
                    .text_color(palette.danger.s700)
                    .child(err),
            )
        })
        .child(
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("board-override-cancel")
                        .secondary()
                        .disabled(busy)
                        .label("취소")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.board_state.override_modal = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("board-override-submit")
                        .primary()
                        .loading(busy)
                        .disabled(busy)
                        .label(confirm_label)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_board_override_modal(window, cx);
                        })),
                ),
        );

    div()
        .id("board-override-modal-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .bg(hsla(0.0, 0.0, 0.0, 0.42))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if this.board_state.busy_ticket_gid.is_none() {
                    this.board_state.override_modal = None;
                    cx.notify();
                }
            }),
        )
        .child(card)
        .into_any_element()
}

pub fn render_board_review_modal(
    modal: &BoardReviewModal,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let pr_url = modal.pr_url.clone();

    let mut body_col = v_flex()
        .id("board-review-modal-scroll")
        .flex_1()
        .min_h_0()
        .max_h(rems(28.0))
        .overflow_y_scrollbar()
        .gap_3();

    if let Some(summary) = modal.summary.as_ref() {
        body_col = body_col.child(
            v_flex()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.background)
                .p_3()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(palette.text_muted)
                        .child("최신 리뷰 요약"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(palette.text_main)
                        .child(summary.clone()),
                ),
        );
    }

    if modal.loading {
        body_col = body_col.child(
            div()
                .py_4()
                .text_sm()
                .text_color(palette.text_muted)
                .child("리뷰 이력을 불러오는 중…"),
        );
    } else if let Some(err) = modal.error.as_ref() {
        body_col = body_col.child(
            div()
                .text_xs()
                .text_color(palette.danger.s700)
                .child(format!("리뷰 목록을 불러오지 못했어요: {err}")),
        );
    } else if modal.reviews.is_empty() {
        body_col = body_col.child(
            div()
                .py_4()
                .text_sm()
                .text_color(palette.text_muted)
                .child("저장된 상세 리뷰 기록이 없어요."),
        );
    } else {
        for (idx, rev) in modal.reviews.iter().enumerate() {
            let v_badge = verdict_meta(&rev.verdict)
                .map(|(lbl, tone)| pill_badge(lbl, tone_to_pill(tone), palette, None));
            let comment_url = rev
                .comment_url
                .as_ref()
                .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
                .cloned();
            let sha = rev
                .head_sha
                .as_deref()
                .map(|s| s.chars().take(7).collect::<String>());
            body_col = body_col.child(
                v_flex()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_3()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .when_some(v_badge, |row, b| row.child(b))
                                    .when_some(rev.source.as_ref(), |row, src| {
                                        row.child(pill_badge(
                                            src.clone(),
                                            PillTone::Neutral,
                                            palette,
                                            None,
                                        ))
                                    })
                                    .when_some(sha, |row, s| {
                                        row.child(
                                            div()
                                                .text_xs()
                                                .text_color(palette.text_muted)
                                                .child(s),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(palette.text_muted)
                                            .child(format_relative_time(&rev.created_at)),
                                    )
                                    .when_some(comment_url, |row, url| {
                                        row.child(
                                            div()
                                                .id(("review-modal-comment-link", idx))
                                                .cursor_pointer()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(palette.primary)
                                                .hover(|s| s.underline())
                                                .on_click(move |_, _, cx| cx.open_url(&url))
                                                .child("코멘트 열기"),
                                        )
                                    }),
                            ),
                    )
                    .when(!rev.summary.trim().is_empty(), |col| {
                        col.child(
                            div()
                                .text_sm()
                                .font_medium()
                                .text_color(palette.text_main)
                                .child(rev.summary.clone()),
                        )
                    })
                    .when(!rev.body.trim().is_empty() && rev.body != rev.summary, |col| {
                        col.child(
                            div()
                                .rounded_md()
                                .bg(palette.background)
                                .p_2p5()
                                .text_xs()
                                .text_color(palette.text_main)
                                .child(rev.body.clone()),
                        )
                    }),
            );
        }
    }

    let card = v_flex()
        .id("board-review-modal-card")
        .w(rems(42.0))
        .max_w(px(720.0))
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .shadow_xl()
        .p_5()
        .gap_3()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .text_base()
                                .font_bold()
                                .text_color(palette.text_main)
                                .truncate()
                                .child(format!("{} · PR #{} 리뷰 상세", modal.ticket_key, modal.pr_number)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .truncate()
                                .child(modal.ticket_name.clone()),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .child(
                            Button::new("review-modal-open-pr")
                                .secondary()
                                .icon(IconName::ExternalLink)
                                .label("PR 열기")
                                .on_click(move |_, _, cx| cx.open_url(&pr_url)),
                        )
                        .child(
                            Button::new("review-modal-close")
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.board_state.review_modal = None;
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(body_col);

    div()
        .id("board-review-modal-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .bg(hsla(0.0, 0.0, 0.0, 0.42))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.board_state.review_modal = None;
                cx.notify();
            }),
        )
        .child(card)
        .into_any_element()
}
