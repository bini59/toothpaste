use crate::board_view::tone_to_pill;
use crate::context_menu::{
    TextInputTarget, TicketMenuContext, build_ticket_menu_items, with_text_input_context_menu,
};
use crate::shell::{DesktopShell, DirectNavRoute};
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{
    PillTone, format_relative_time, pill_badge, server_color_badge, text_secondary_size,
    toggle_switch,
};
use chrono::Utc;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, rems,
};
use tp_core::{
    BLOCKED_STAGES, Project, ServerProfile, TicketSortMode, TicketTableFilter, TicketTableRow,
    available_ticket_projects, available_ticket_repos, available_ticket_stages,
    build_ticket_table_rows, compute_ticket_card_context, format_ticket_done_date,
    resolve_ticket_project_id, stage_meta,
};

#[derive(Debug, Clone, Default)]
pub struct TicketsViewState {
    pub filter: TicketTableFilter,
    pub action_error: Option<String>,
    pub action_notice: Option<String>,
}

impl TicketsViewState {
    pub fn reset_for_profile_switch(&mut self) {
        self.filter = TicketTableFilter::default();
        self.action_error = None;
        self.action_notice = None;
    }
}

pub fn render_tickets_view(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    scoped_project: Option<&Project>,
    search_input: &Entity<InputState>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let state = &shell.tickets_state;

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
                            .child("전체 티켓"),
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
                        Button::new("tickets-refresh")
                            .secondary()
                            .icon(IconName::RefreshCw)
                            .loading(shell.board_state.refreshing)
                            .disabled(shell.board_state.refreshing)
                            .label("새로고침")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_board_state(cx);
                            })),
                    ),
            )
    });

    let Some(dashboard) = shell.dashboard_state.as_ref() else {
        return v_flex()
            .flex_1()
            .min_h_0()
            .p_6()
            .gap_4()
            .when_some(header, |col, h| col.child(h))
            .child(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_6()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("티켓 목록을 불러오는 중이에요…"),
            )
            .into_any_element();
    };

    let now = Utc::now();
    let rows = build_ticket_table_rows(dashboard, scoped_project, &state.filter, now);
    let projects = available_ticket_projects(dashboard, scoped_project);
    let repos = available_ticket_repos(dashboard, scoped_project);
    let stages = available_ticket_stages(dashboard, scoped_project);

    // Controls row: search input + sort buttons + include_done toggle (project) + count
    let mut top_controls = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(rems(16.0))
                .child(with_text_input_context_menu(
                    TextInputTarget::TicketsSearch,
                    Input::new(search_input),
                    cx,
                )),
        );

    for sort_mode in TicketSortMode::ALL {
        let active = state.filter.sort == sort_mode;
        top_controls = top_controls.child(filter_chip(
            ("tickets-sort", sort_mode as usize),
            sort_mode.label(),
            active,
            &palette,
            cx.listener(move |this, _, _, cx| {
                this.tickets_state.filter.sort = sort_mode;
                cx.notify();
            }),
        ));
    }

    if scoped_project.is_some() {
        let inc = state.filter.include_done;
        top_controls = top_controls.child(toggle_switch(
            "tickets-include-done",
            inc,
            "완료 포함",
            &palette,
            cx.listener(|this, _, _, cx| {
                this.tickets_state.filter.include_done = !this.tickets_state.filter.include_done;
                cx.notify();
            }),
        ));
    }

    top_controls = top_controls.child(
        div()
            .ml_auto()
            .text_size(text_secondary_size())
            .text_color(palette.text_muted)
            .child(format!("{}개", rows.len())),
    );

    // Filter chips: projects (global only), repos, stages
    let mut filter_rows = v_flex().w_full().gap_1p5();

    if scoped_project.is_none() && !projects.is_empty() {
        let mut proj_bar = h_flex().w_full().flex_wrap().items_center().gap_1p5().child(
            div()
                .text_size(rems(0.72))
                .font_medium()
                .text_color(palette.text_muted)
                .child("프로젝트:"),
        );
        proj_bar = proj_bar.child(filter_chip(
            "tickets-proj-all",
            "전체",
            state.filter.project.is_none(),
            &palette,
            cx.listener(|this, _, _, cx| {
                this.tickets_state.filter.project = None;
                cx.notify();
            }),
        ));
        for (idx, p) in projects.iter().enumerate() {
            let active = state.filter.project.as_deref() == Some(p.as_str());
            let p_clone = p.clone();
            proj_bar = proj_bar.child(filter_chip(
                ("tickets-proj", idx),
                p,
                active,
                &palette,
                cx.listener(move |this, _, _, cx| {
                    this.tickets_state.filter.project = Some(p_clone.clone());
                    cx.notify();
                }),
            ));
        }
        filter_rows = filter_rows.child(proj_bar);
    }

    if !repos.is_empty() {
        let mut repo_bar = h_flex().w_full().flex_wrap().items_center().gap_1p5().child(
            div()
                .text_size(rems(0.72))
                .font_medium()
                .text_color(palette.text_muted)
                .child("레포:"),
        );
        repo_bar = repo_bar.child(filter_chip(
            "tickets-repo-all",
            "전체",
            state.filter.repo.is_none(),
            &palette,
            cx.listener(|this, _, _, cx| {
                this.tickets_state.filter.repo = None;
                cx.notify();
            }),
        ));
        for (idx, r) in repos.iter().enumerate() {
            let active = state.filter.repo.as_deref() == Some(r.as_str());
            let r_clone = r.clone();
            repo_bar = repo_bar.child(filter_chip(
                ("tickets-repo", idx),
                r,
                active,
                &palette,
                cx.listener(move |this, _, _, cx| {
                    this.tickets_state.filter.repo = Some(r_clone.clone());
                    cx.notify();
                }),
            ));
        }
        filter_rows = filter_rows.child(repo_bar);
    }

    if !stages.is_empty() {
        let mut stage_bar = h_flex().w_full().flex_wrap().items_center().gap_1p5().child(
            div()
                .text_size(rems(0.72))
                .font_medium()
                .text_color(palette.text_muted)
                .child("단계:"),
        );
        stage_bar = stage_bar.child(filter_chip(
            "tickets-stage-all",
            "전체",
            state.filter.stage.is_none(),
            &palette,
            cx.listener(|this, _, _, cx| {
                this.tickets_state.filter.stage = None;
                cx.notify();
            }),
        ));
        for (idx, st) in stages.iter().enumerate() {
            let (label, _) = stage_meta(st);
            let active = state.filter.stage.as_deref() == Some(st.as_str());
            let st_clone = st.clone();
            stage_bar = stage_bar.child(filter_chip(
                ("tickets-stage", idx),
                label,
                active,
                &palette,
                cx.listener(move |this, _, _, cx| {
                    this.tickets_state.filter.stage = Some(st_clone.clone());
                    cx.notify();
                }),
            ));
        }
        filter_rows = filter_rows.child(stage_bar);
    }

    // Table
    let table_header = h_flex()
        .w_full()
        .items_center()
        .gap_3()
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.grey.s50)
        .px_3p5()
        .py_2()
        .text_size(rems(0.74))
        .font_semibold()
        .text_color(palette.text_muted)
        .child(div().w(rems(6.5)).flex_shrink_0().child("키"))
        .child(div().flex_1().min_w_0().child("제목"))
        .child(div().w(rems(9.0)).flex_shrink_0().child(if scoped_project.is_some() {
            "레포"
        } else {
            "프로젝트 / 레포"
        }))
        .child(div().w(rems(8.5)).flex_shrink_0().child("단계"))
        .child(div().w(rems(6.0)).flex_shrink_0().child("기한"))
        .child(div().w(rems(5.5)).flex_shrink_0().child("PR / 최근"))
        .child(div().w(rems(6.0)).flex_shrink_0().child("완료일"))
        .child(div().w(rems(9.5)).flex_shrink_0().child("작업"));

    let mut table_body = v_flex().w_full();
    if rows.is_empty() {
        table_body = table_body.child(
            div()
                .w_full()
                .py_10()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("조건에 맞는 티켓이 없어요."),
        );
    } else {
        for (idx, row) in rows.iter().enumerate() {
            table_body = table_body.child(render_ticket_row(
                idx,
                row,
                dashboard,
                &shell.chat_state.projects,
                scoped_project,
                shell.board_state.is_ticket_busy(&row.ticket.gid),
                &palette,
                cx,
            ));
        }
    }

    let table_card = v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden()
        .child(table_header)
        .child(table_body);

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
                Button::new("tickets-error-dismiss")
                    .ghost()
                    .small()
                    .label("닫기")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tickets_state.action_error = None;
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
                Button::new("tickets-notice-dismiss")
                    .ghost()
                    .small()
                    .label("닫기")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tickets_state.action_notice = None;
                        cx.notify();
                    })),
            )
    });

    v_flex()
        .id("tickets-view-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .p_6()
        .gap_4()
        .when_some(header, |col, h| col.child(h))
        .when_some(error_banner, |col, b| col.child(b))
        .when_some(notice_banner, |col, b| col.child(b))
        .child(top_controls)
        .child(filter_rows)
        .child(table_card)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_ticket_row(
    idx: usize,
    row: &TicketTableRow,
    dashboard: &tp_core::DashboardState,
    projects: &[Project],
    scoped_project: Option<&Project>,
    is_busy: bool,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let t = &row.ticket;
    let (stage_label, stage_tone) = stage_meta(&t.stage);
    let is_blocked = BLOCKED_STAGES.contains(&t.stage.as_str());
    let repos_text = if row.repos.is_empty() {
        "-".to_string()
    } else {
        row.repos.join(", ")
    };
    let proj_or_repo = if scoped_project.is_some() {
        repos_text.clone()
    } else {
        match t.project_name.as_deref().filter(|s| !s.is_empty()) {
            Some(p) if repos_text != "-" => format!("{p} · {repos_text}"),
            Some(p) => p.to_string(),
            None => repos_text,
        }
    };
    let due_text = t
        .due_on
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("-")
        .to_string();

    let ticket_url = (!t.url.is_empty()).then(|| t.url.clone());
    let key_board = t.key.clone();
    let gid_board = t.gid.clone();
    let gid_history = t.gid.clone();
    let history_project_id = scoped_project
        .map(|p| p.id.clone())
        .or_else(|| resolve_ticket_project_id(dashboard, projects, t));

    let pr_info = row.latest_pr.as_ref().map(|p| (p.number, p.url.clone()));
    let done_text = format_ticket_done_date(row.done_date.as_deref());
    let changed_rel = row
        .latest_changed
        .as_deref()
        .map(format_relative_time)
        .unwrap_or_else(|| "-".to_string());

    let ticket_gid_menu = t.gid.clone();
    let scoped_project_id_menu = scoped_project.map(|p| p.id.clone());

    h_flex()
        .id(("tickets-row", idx))
        .w_full()
        .items_center()
        .gap_3()
        .border_b_1()
        .border_color(palette.border)
        .px_3p5()
        .py_2p5()
        .hover(|s| s.bg(palette.grey.s50))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                let Some(dashboard) = this.dashboard_state.as_ref() else {
                    return;
                };
                let Some(ticket) = dashboard
                    .tickets
                    .iter()
                    .find(|item| item.gid == ticket_gid_menu)
                else {
                    return;
                };
                let card_ctx = compute_ticket_card_context(dashboard, ticket);
                let project_id = scoped_project_id_menu.clone().or_else(|| {
                    resolve_ticket_project_id(dashboard, &this.chat_state.projects, ticket)
                });
                let is_busy = this.board_state.is_ticket_busy(&ticket.gid);
                let menu_ctx =
                    TicketMenuContext::from_ticket(ticket, &card_ctx, project_id, is_busy);
                this.open_context_menu(
                    ev.position,
                    build_ticket_menu_items(&menu_ctx),
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .w(rems(6.5))
                .flex_shrink_0()
                .min_w_0()
                .overflow_hidden()
                .text_xs()
                .font_semibold()
                .child({
                    let key_tooltip = t.key.clone();
                    if let Some(url) = ticket_url {
                        div()
                            .id(("tickets-key-link", idx))
                            .cursor_pointer()
                            .min_w_0()
                            .max_w_full()
                            .truncate()
                            .text_color(palette.primary)
                            .hover(|s| s.underline())
                            .tooltip(move |window, cx| {
                                Tooltip::new(key_tooltip.clone()).build(window, cx)
                            })
                            .on_click(move |_, _, cx| cx.open_url(&url))
                            .child(t.key.clone())
                            .into_any_element()
                    } else {
                        div()
                            .id(("tickets-key-text", idx))
                            .min_w_0()
                            .max_w_full()
                            .truncate()
                            .text_color(palette.text_main)
                            .tooltip(move |window, cx| {
                                Tooltip::new(key_tooltip.clone()).build(window, cx)
                            })
                            .child(t.key.clone())
                            .into_any_element()
                    }
                }),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .font_medium()
                        .text_color(palette.text_main)
                        .truncate()
                        .child(t.name.clone()),
                )
                .when_some(
                    t.parent_name.as_deref().filter(|s| !s.is_empty()),
                    |col, parent| {
                        col.child(
                            div()
                                .text_size(rems(0.72))
                                .text_color(palette.text_muted)
                                .truncate()
                                .child(format!("상위: {parent}")),
                        )
                    },
                ),
        )
        .child(
            div()
                .w(rems(9.0))
                .flex_shrink_0()
                .text_xs()
                .text_color(palette.text_muted)
                .truncate()
                .child(proj_or_repo),
        )
        .child(
            h_flex()
                .w(rems(8.5))
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(pill_badge(stage_label, tone_to_pill(stage_tone), palette, None))
                .when(row.is_paused, |r| {
                    r.child(pill_badge("일시정지됨", PillTone::Warning, palette, None))
                }),
        )
        .child(
            div()
                .w(rems(6.0))
                .flex_shrink_0()
                .text_xs()
                .text_color(if row.overdue {
                    palette.danger.s700
                } else {
                    palette.text_muted
                })
                .when(row.overdue, |d| d.font_semibold())
                .child(due_text),
        )
        .child(
            v_flex()
                .w(rems(5.5))
                .flex_shrink_0()
                .gap_0p5()
                .when_some(pr_info, |col, (num, url)| {
                    col.child(
                        div()
                            .id(("tickets-pr-link", idx))
                            .cursor_pointer()
                            .text_xs()
                            .font_medium()
                            .text_color(palette.primary)
                            .hover(|s| s.underline())
                            .on_click(move |_, _, cx| cx.open_url(&url))
                            .child(format!("PR #{num}")),
                    )
                })
                .child(
                    div()
                        .text_size(rems(0.7))
                        .text_color(palette.text_muted)
                        .truncate()
                        .child(changed_rel),
                ),
        )
        .child(
            div()
                .w(rems(6.0))
                .flex_shrink_0()
                .text_xs()
                .text_color(palette.text_muted)
                .child(done_text),
        )
        .child({
            let mut action_cell = h_flex()
                .w(rems(9.5))
                .flex_shrink_0()
                .items_center()
                .gap_1();
            if row.is_active_run {
                let gid_pause = t.gid.clone();
                action_cell = action_cell
                    .child(
                        Button::new(("tickets-pause", idx))
                            .secondary()
                            .small()
                            .loading(is_busy)
                            .disabled(is_busy)
                            .label("일시정지")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pause_board_ticket(&gid_pause, cx);
                            })),
                    )
                    .child(
                        Button::new(("tickets-open-active", idx))
                            .primary()
                            .small()
                            .label("개입")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_blocked_ticket(
                                    history_project_id.clone(),
                                    gid_history.clone(),
                                    cx,
                                );
                            })),
                    );
            } else if row.is_paused {
                if row.can_resume {
                    let gid_resume = t.gid.clone();
                    action_cell = action_cell.child(
                        Button::new(("tickets-resume", idx))
                            .primary()
                            .small()
                            .loading(is_busy)
                            .disabled(is_busy)
                            .label("재개")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.resume_board_ticket(&gid_resume, cx);
                            })),
                    );
                }
                action_cell = action_cell.child(
                    Button::new(("tickets-open-paused", idx))
                        .secondary()
                        .small()
                        .label("이력")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_blocked_ticket(
                                history_project_id.clone(),
                                gid_history.clone(),
                                cx,
                            );
                        })),
                );
            } else if is_blocked {
                action_cell = action_cell.child(
                    Button::new(("tickets-open-blocked", idx))
                        .primary()
                        .small()
                        .label("이력")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_blocked_ticket(
                                history_project_id.clone(),
                                gid_history.clone(),
                                cx,
                            );
                        })),
                );
            } else {
                action_cell = action_cell.child(
                    Button::new(("tickets-open-board", idx))
                        .secondary()
                        .small()
                        .label("보드")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_route(
                                DirectNavRoute::Board {
                                    ticket_key: Some(key_board.clone()),
                                    ticket_gid: Some(gid_board.clone()),
                                    project_id: None,
                                },
                                cx,
                            );
                        })),
                );
            }
            action_cell
        })
        .into_any_element()
}

fn filter_chip(
    id: impl Into<gpui_kit::ElementId>,
    label: &str,
    active: bool,
    palette: &TpPalette,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .cursor_pointer()
        .rounded_full()
        .border_1()
        .border_color(if active {
            palette.primary
        } else {
            palette.border
        })
        .bg(if active {
            palette.primary_scale.s50
        } else {
            palette.surface
        })
        .px_2p5()
        .py_1()
        .text_xs()
        .font_medium()
        .text_color(if active {
            palette.primary_scale.s700
        } else {
            palette.text_main
        })
        .hover(|s| {
            if active {
                s
            } else {
                s.bg(palette.grey.s50)
            }
        })
        .on_click(on_click)
        .child(label.to_string())
        .into_any_element()
}
