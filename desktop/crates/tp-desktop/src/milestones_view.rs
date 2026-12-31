use crate::board_view::{filter_chip, render_ticket_card, tone_to_pill};
use crate::context_menu::{MilestoneMenuContext, build_milestone_menu_items};
use crate::shell::{DesktopShell, DirectNavRoute, ProjectTab};
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{
    HorizontalScrollRow, PillTone, format_relative_time, pill_badge, server_color_badge,
    text_badge_size, text_secondary_size,
};
use chrono::Utc;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Disableable as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px, relative, rems,
};
use std::collections::HashMap;
use tp_core::{
    DashboardState, DevCheck, DevConflict, DevServer, ExternalMilestoneSubtask, MILESTONE_COLUMNS,
    MilestoneData, Project, ServerProfile, Ticket, build_milestones_snapshot,
    dev_server_url_for_base, find_milestone, milestone_column_tone,
    short_milestone_repo, stage_meta,
};

#[derive(Debug, Clone)]
pub struct OtherSubtasksConflictModal {
    pub parent_gid: String,
    pub milestone_name: String,
    pub message: String,
    pub count: usize,
    pub subtasks: Vec<ExternalMilestoneSubtask>,
}

#[derive(Debug, Clone, Default)]
pub struct DevServerPanelState {
    pub check: Option<DevCheck>,
    pub busy: Option<String>,
    pub error: Option<String>,
    pub confirming_kill: bool,
    pub alt_port_text: String,
}

#[derive(Debug, Clone, Default)]
pub struct MilestonesViewState {
    pub project_filter: Option<String>,
    pub show_finished: bool,
    pub confirming_done_gid: Option<String>,
    pub done_busy_gid: Option<String>,
    pub other_subtasks_modal: Option<OtherSubtasksConflictModal>,
    pub action_error: Option<String>,
    pub action_notice: Option<String>,
    pub dev_panels: HashMap<String, DevServerPanelState>,
    pub active_dev_port_gid: Option<String>,
}

impl MilestonesViewState {
    pub fn reset_for_profile_switch(&mut self) {
        self.project_filter = None;
        self.show_finished = false;
        self.confirming_done_gid = None;
        self.done_busy_gid = None;
        self.other_subtasks_modal = None;
        self.action_error = None;
        self.action_notice = None;
        self.dev_panels.clear();
        self.active_dev_port_gid = None;
    }
}

fn empty_condition_chips(source: Option<&str>, tag: &str) -> Vec<String> {
    match source {
        Some("github") => vec![
            "GitHub".to_string(),
            format!("라벨: {tag}"),
            "sub-issue 연결".to_string(),
        ],
        Some("asana") => vec![
            "Asana".to_string(),
            format!("태그: {tag}"),
            "하위 태스크 연결".to_string(),
        ],
        Some("notion") => vec![
            "Notion".to_string(),
            "마일스톤 DB".to_string(),
            "관계형 행 연결".to_string(),
        ],
        _ => vec![
            format!("라벨·태그: {tag}"),
            "sub-issue·하위작업".to_string(),
            "Notion DB".to_string(),
        ],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepState {
    Done,
    Current,
    Pending,
}

fn build_milestone_steps(m: &MilestoneData) -> [(&'static str, String, StepState); 4] {
    let total = m.total_subtasks();
    let done = m.landed_subtasks();
    let pct = if total > 0 {
        ((done as f32 / total as f32) * 100.0).round() as usize
    } else {
        0
    };
    let busy = m.busy_subtasks_count;
    let active_ms: Vec<&Ticket> = {
        let open: Vec<&Ticket> = m
            .ms
            .iter()
            .filter(|t| t.stage != "closed" && t.stage != "skipped")
            .collect();
        if open.is_empty() {
            m.ms.iter().collect()
        } else {
            open
        }
    };
    let is_all_finished = !m.ms.is_empty()
        && m.ms.iter().all(|t| {
            matches!(
                t.stage.as_str(),
                "staged" | "merged" | "done" | "closed" | "skipped"
            )
        });
    let has_deploying = active_ms.iter().any(|t| t.stage == "deploying");
    let has_approval = active_ms
        .iter()
        .any(|t| matches!(t.stage.as_str(), "reviewed" | "approving"));
    let has_pr_review = active_ms.iter().any(|t| {
        matches!(
            t.stage.as_str(),
            "agent_done"
                | "pr_open"
                | "rework"
                | "conflict"
                | "reviewed"
                | "approving"
                | "deploying"
                | "staged"
                | "merged"
                | "done"
        )
    });
    let done_marked = active_ms.iter().any(|t| t.ms_done_at.is_some())
        || has_pr_review
        || is_all_finished;

    let step4 = if is_all_finished {
        StepState::Done
    } else if has_approval || has_deploying {
        StepState::Current
    } else {
        StepState::Pending
    };
    let step3 = if step4 != StepState::Pending {
        StepState::Done
    } else if done_marked {
        StepState::Current
    } else {
        StepState::Pending
    };
    let step2 = if done_marked {
        StepState::Done
    } else if total > 0 && busy == 0 && done > 0 {
        StepState::Current
    } else {
        StepState::Pending
    };
    let step1 = if done_marked || (total > 0 && busy == 0 && done > 0) {
        StepState::Done
    } else {
        StepState::Current
    };

    [
        (
            "1·하위작업 완료율",
            if total > 0 {
                format!("{done}/{total} · {pct}%")
            } else {
                "0/0".to_string()
            },
            step1,
        ),
        (
            "2·작업 완료",
            if done_marked {
                "완료됨".to_string()
            } else if busy > 0 {
                format!("진행 중 {busy}")
            } else if total > 0 {
                "완료 대기".to_string()
            } else {
                "-".to_string()
            },
            step2,
        ),
        (
            "3·PR·AI 리뷰",
            match step3 {
                StepState::Done => "리뷰 완료".to_string(),
                StepState::Current => "리뷰 중".to_string(),
                StepState::Pending => "-".to_string(),
            },
            step3,
        ),
        (
            "4·staging 승인",
            if is_all_finished {
                "완료".to_string()
            } else if has_deploying {
                "반영 중".to_string()
            } else if has_approval {
                "승인 대기".to_string()
            } else {
                "-".to_string()
            },
            step4,
        ),
    ]
}

fn render_milestone_stepper(m: &MilestoneData, palette: &TpPalette) -> AnyElement {
    let steps = build_milestone_steps(m);
    let mut row = h_flex().w_full().flex_wrap().items_stretch().gap_2();
    for (label, meta, state) in steps {
        let (border, bg, title_fg, meta_fg, indicator): (_, _, _, _, AnyElement) = match state {
            StepState::Done => (
                palette.success.s200,
                palette.success.s50,
                palette.success.s800,
                palette.success.s700,
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .size(rems(1.0))
                    .rounded_full()
                    .bg(palette.success.s100)
                    .text_color(palette.success.s800)
                    .child(Icon::new(IconName::Check).size(rems(0.65)))
                    .into_any_element(),
            ),
            StepState::Current => (
                palette.primary_scale.s300,
                palette.primary_scale.s50,
                palette.primary_scale.s700,
                palette.primary_scale.s700,
                div()
                    .flex_shrink_0()
                    .size(rems(0.6))
                    .rounded_full()
                    .bg(palette.primary)
                    .into_any_element(),
            ),
            StepState::Pending => (
                palette.border,
                palette.grey.s50,
                palette.text_muted,
                palette.text_muted,
                div()
                    .flex_shrink_0()
                    .size(rems(0.6))
                    .rounded_full()
                    .bg(palette.grey.s300)
                    .into_any_element(),
            ),
        };
        row = row.child(
            v_flex()
                .flex_1()
                .min_w(rems(9.5))
                .gap_1()
                .rounded_lg()
                .border_1()
                .border_color(border)
                .bg(bg)
                .px_3()
                .py_2()
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(indicator)
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .font_semibold()
                                .text_color(title_fg)
                                .child(label),
                        ),
                )
                .child(
                    div()
                        .pl_4()
                        .text_size(text_badge_size())
                        .when(state == StepState::Current, |d| d.font_medium())
                        .text_color(meta_fg)
                        .child(meta),
                ),
        );
    }
    row.into_any_element()
}

fn render_empty_milestones(
    scoped_project: Option<&Project>,
    projects: &[Project],
    milestone_tag: &str,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let inferred_source: Option<&str> = if let Some(p) = scoped_project {
        p.source.as_deref()
    } else {
        let mut unique: Vec<&str> = projects
            .iter()
            .filter_map(|p| p.source.as_deref())
            .filter(|s| !s.is_empty() && *s != "none")
            .collect();
        unique.sort_unstable();
        unique.dedup();
        (unique.len() == 1).then(|| unique[0])
    };
    let chips = empty_condition_chips(inferred_source, milestone_tag);
    let mut chip_row = h_flex().flex_wrap().justify_center().items_center().gap_1p5();
    for label in chips {
        chip_row = chip_row.child(pill_badge(label, PillTone::Neutral, palette, None));
    }
    let project_id_for_chat = scoped_project.map(|p| p.id.clone());

    v_flex()
        .w_full()
        .items_center()
        .gap_3()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_6()
        .child(
            div()
                .text_sm()
                .font_medium()
                .text_color(palette.text_main)
                .child(if scoped_project.is_some() {
                    "이 프로젝트의 마일스톤이 없어요."
                } else {
                    "아직 마일스톤이 없어요."
                }),
        )
        .child(chip_row)
        .child(
            Button::new("ms-empty-create")
                .primary()
                .small()
                .icon(IconName::Plus)
                .label("마일스톤 만들기")
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(pid) = project_id_for_chat.clone() {
                        this.open_project(pid, ProjectTab::Chat, None, cx);
                    } else {
                        this.set_route(
                            DirectNavRoute::GlobalChat {
                                conversation_id: None,
                            },
                            cx,
                        );
                    }
                })),
        )
        .into_any_element()
}

pub fn render_milestones_view(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    milestone_gid: Option<&str>,
    scoped_project: Option<&Project>,
    reply_input: &Entity<TextareaState>,
    dev_port_input: &Entity<InputState>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;

    if let Some(gid) = milestone_gid {
        return render_milestone_detail(
            shell,
            profile,
            gid,
            reply_input,
            dev_port_input,
            &theme,
            cx,
        );
    }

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
                            .child("마일스톤"),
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
                        Button::new("ms-refresh")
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
        return render_loading_or_error(shell, header, &palette);
    };

    let snapshot = build_milestones_snapshot(
        dashboard,
        shell.milestones_state.project_filter.as_deref(),
        scoped_project,
    );

    let mut filter_bar = h_flex().w_full().flex_wrap().items_center().gap_1p5();
    let show_filter_bar = scoped_project.is_none() && !snapshot.projects.is_empty();
    if show_filter_bar {
        filter_bar = filter_bar.child(filter_chip(
            "ms-proj-all",
            "모든 프로젝트",
            snapshot.selected_project.is_none(),
            &palette,
            cx.listener(|this, _, _, cx| {
                this.milestones_state.project_filter = None;
                cx.notify();
            }),
        ));
        for (idx, proj) in snapshot.projects.iter().enumerate() {
            let proj_name = proj.clone();
            let active = snapshot.selected_project.as_deref() == Some(proj.as_str());
            filter_bar = filter_bar.child(filter_chip(
                ("ms-proj", idx),
                proj,
                active,
                &palette,
                cx.listener(move |this, _, _, cx| {
                    this.milestones_state.project_filter = Some(proj_name.clone());
                    cx.notify();
                }),
            ));
        }
    }

    let mut content = v_flex()
        .id("milestones-list-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .gap_5()
        .pb_6();

    if snapshot.active.is_empty() && snapshot.finished.is_empty() {
        content = content.child(render_empty_milestones(
            scoped_project,
            &shell.chat_state.projects,
            &snapshot.milestone_tag,
            &palette,
            cx,
        ));
    } else {
        if snapshot.active.is_empty() {
            content = content.child(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_5()
                    .text_center()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("진행 중인 마일스톤이 없어요."),
            );
        } else {
            let mut active_grid = h_flex().w_full().flex_wrap().items_stretch().gap_3p5();
            for (idx, m) in snapshot.active.iter().enumerate() {
                active_grid = active_grid.child(render_milestone_list_card(idx, m, &palette, cx));
            }
            content = content.child(active_grid);
        }

        if !snapshot.finished.is_empty() {
            let show_finished = shell.milestones_state.show_finished;
            let count = snapshot.finished.len();
            let mut finished_section = v_flex()
                .w_full()
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .overflow_hidden()
                .child(
                    h_flex()
                        .id("ms-finished-toggle")
                        .cursor_pointer()
                        .w_full()
                        .items_center()
                        .gap_2()
                        .px_4()
                        .py_3()
                        .hover(|s| s.bg(palette.grey.s50))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.milestones_state.show_finished =
                                !this.milestones_state.show_finished;
                            cx.notify();
                        }))
                        .child(
                            Icon::new(if show_finished {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .size(rems(1.0)),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("완료 · 닫힘 마일스톤"),
                        )
                        .child(pill_badge(
                            count.to_string(),
                            PillTone::Neutral,
                            &palette,
                            None,
                        ))
                        .when(!show_finished, |row| {
                            row.child(
                                div()
                                    .ml_auto()
                                    .text_size(text_secondary_size())
                                    .text_color(palette.text_muted)
                                    .child("눌러서 펼치기"),
                            )
                        }),
                );

            if show_finished {
                let mut done_grid = h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_stretch()
                    .gap_3p5()
                    .border_t_1()
                    .border_color(palette.border)
                    .p_4();
                for (idx, m) in snapshot.finished.iter().enumerate() {
                    done_grid = done_grid.child(render_milestone_list_card(
                        10_000 + idx,
                        m,
                        &palette,
                        cx,
                    ));
                }
                finished_section = finished_section.child(done_grid);
            }
            content = content.child(finished_section);
        }
    }

    let notice_banner = shell.milestones_state.action_notice.as_ref().map(|msg| {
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
                Button::new("ms-list-notice-dismiss")
                    .ghost()
                    .small()
                    .label("닫기")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.milestones_state.action_notice = None;
                        cx.notify();
                    })),
            )
    });

    v_flex()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .p_6()
        .gap_4()
        .when_some(header, |col, h| col.child(h))
        .when_some(notice_banner, |col, b| col.child(b))
        .when(show_filter_bar, |col| col.child(filter_bar))
        .child(content)
        .into_any_element()
}

fn render_milestone_list_card(
    idx: usize,
    m: &MilestoneData,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let gid = m.gid.clone();
    let gid_menu = m.gid.clone();
    v_flex()
        .id(("ms-list-card", idx))
        .cursor_pointer()
        .w(rems(22.5))
        .flex_grow(1.0)
        .max_w(rems(32.0))
        .gap_2p5()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .hover(|s| s.border_color(palette.primary))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                if let Some(dashboard) = this.dashboard_state.as_ref()
                    && let Some(milestone) = find_milestone(dashboard, &gid_menu)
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
        .on_click(cx.listener(move |this, _, _, cx| {
            this.set_route(
                DirectNavRoute::Milestones {
                    milestone_gid: Some(gid.clone()),
                },
                cx,
            );
        }))
        .child(
            div()
                .text_size(text_badge_size())
                .font_medium()
                .text_color(palette.text_muted)
                .child(m.project.clone().unwrap_or_else(|| "-".to_string())),
        )
        .child(
            div()
                .text_base()
                .font_bold()
                .text_color(palette.text_main)
                .child(m.name.clone()),
        )
        .child(render_repo_badges(m, palette))
        .child(render_progress(m, palette))
        .into_any_element()
}

fn render_repo_badges(m: &MilestoneData, palette: &TpPalette) -> AnyElement {
    if m.ms.is_empty() {
        return div()
            .text_size(text_badge_size())
            .text_color(palette.text_muted)
            .child("아직 투입된 하위작업이 없어요")
            .into_any_element();
    }
    let mut row = h_flex().flex_wrap().items_center().gap_2();
    for t in &m.ms {
        let (label, tone) = stage_meta(&t.stage);
        row = row.child(
            h_flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_size(text_badge_size())
                        .font_medium()
                        .text_color(palette.text_muted)
                        .child(short_milestone_repo(&t.gid).to_string()),
                )
                .child(pill_badge(label, tone_to_pill(tone), palette, None)),
        );
    }
    row.into_any_element()
}

fn render_progress(m: &MilestoneData, palette: &TpPalette) -> AnyElement {
    let ratio = m.progress_ratio();
    let mut legend = h_flex().flex_wrap().items_center().gap_x_3().gap_y_1();
    for (i, col) in MILESTONE_COLUMNS.iter().enumerate() {
        let count = m.column_counts[i];
        let is_blocked_alert = i == 2 && count > 0;
        legend = legend.child(
            h_flex()
                .gap_1()
                .items_center()
                .text_size(text_badge_size())
                .text_color(if is_blocked_alert {
                    palette.danger.s700
                } else {
                    palette.text_muted
                })
                .child(col.title)
                .child(
                    div()
                        .font_semibold()
                        .text_color(if is_blocked_alert {
                            palette.danger.s700
                        } else {
                            palette.text_main
                        })
                        .child(count.to_string()),
                ),
        );
    }

    v_flex()
        .w_full()
        .gap_2()
        .child(
            div()
                .w_full()
                .h(rems(0.5))
                .rounded_full()
                .bg(palette.grey.s200)
                .overflow_hidden()
                .when(ratio > 0.0, |bar| {
                    bar.child(
                        div()
                            .h_full()
                            .w(relative(ratio))
                            .rounded_full()
                            .bg(palette.success.s500),
                    )
                }),
        )
        .child(legend)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_milestone_detail(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    milestone_gid: &str,
    reply_input: &Entity<TextareaState>,
    dev_port_input: &Entity<InputState>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;

    let top_bar = h_flex()
        .w_full()
        .flex_wrap()
        .justify_between()
        .items_center()
        .gap_3()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    Button::new("ms-back-list")
                        .ghost()
                        .small()
                        .label(shell.milestone_detail_back_label())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate_back_from_milestone_detail(cx);
                        })),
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
                    Button::new("ms-detail-refresh")
                        .secondary()
                        .icon(IconName::RefreshCw)
                        .loading(shell.board_state.refreshing)
                        .disabled(shell.board_state.refreshing)
                        .label("새로고침")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.refresh_board_state(cx);
                        })),
                ),
        );

    let Some(dashboard) = shell.dashboard_state.as_ref() else {
        return render_loading_or_error(shell, Some(top_bar), &palette);
    };

    let Some(m) = find_milestone(dashboard, milestone_gid) else {
        return v_flex()
            .flex_1()
            .min_h_0()
            .p_6()
            .gap_4()
            .child(top_bar)
            .child(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_6()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("이 마일스톤을 찾지 못했어요."),
            )
            .into_any_element();
    };

    let now = Utc::now();
    let ms_state = &shell.milestones_state;

    // Feedback banners (milestone actions + board ticket actions)
    let err_msg = ms_state
        .action_error
        .as_ref()
        .or(shell.board_state.action_error.as_ref())
        .cloned();
    let notice_msg = ms_state
        .action_notice
        .as_ref()
        .or(shell.board_state.action_notice.as_ref())
        .cloned();

    let title_el: AnyElement = if let Some(ext_url) = m.url.clone() {
        let name = m.name.clone();
        div()
            .id("ms-detail-title-link")
            .cursor_pointer()
            .text_xl()
            .font_bold()
            .text_color(palette.text_main)
            .hover(|s| s.text_color(palette.primary))
            .on_click(move |_, _, cx| {
                cx.open_url(&ext_url);
            })
            .child(name)
            .into_any_element()
    } else {
        div()
            .text_xl()
            .font_bold()
            .text_color(palette.text_main)
            .child(m.name.clone())
            .into_any_element()
    };

    let summary_menu_ctx = MilestoneMenuContext::from_milestone(
        &m,
        dashboard,
        ms_state.done_busy_gid.as_deref() == Some(m.gid.as_str()),
        true,
    );

    let summary_card = v_flex()
        .w_full()
        .gap_3()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_5()
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                this.open_context_menu(
                    ev.position,
                    build_milestone_menu_items(&summary_menu_ctx),
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(m.project.clone().unwrap_or_else(|| "-".to_string()))
                .child("·")
                .child(
                    div()
                        .rounded_md()
                        .bg(palette.grey.s100)
                        .px_1p5()
                        .py_0p5()
                        .font_family(theme.typography.mono_family.clone())
                        .text_color(palette.text_main)
                        .child(m.branch.clone()),
                ),
        )
        .child(title_el)
        .child(render_milestone_stepper(&m, &palette))
        .child(render_repo_badges(&m, &palette))
        .child(render_progress(&m, &palette))
        .when(m.has_open_ms, |card| {
            card.child(div().pt_1().child(render_done_controls(&m, ms_state, &palette, cx)))
        });

    // Milestone PR cards section
    let ms_pr_section = (!m.ms.is_empty()).then(|| {
        let mut grid = h_flex().w_full().flex_wrap().items_start().gap_3();
        for (idx, t) in m.ms.iter().enumerate() {
            grid = grid.child(
                div().w(rems(22.0)).flex_grow(1.0).max_w(rems(30.0)).child(
                    render_ticket_card(
                        50_000 + idx,
                        t,
                        dashboard,
                        &shell.chat_state.projects,
                        &shell.board_state,
                        false,
                        false,
                        reply_input,
                        now,
                        theme,
                        cx,
                    ),
                ),
            );
        }
        v_flex()
            .w_full()
            .gap_2p5()
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(palette.text_main)
                            .child("staging으로 가는 마일스톤 PR"),
                    )
                    .child(pill_badge(
                        format!("{} → staging", m.branch),
                        PillTone::Neutral,
                        &palette,
                        None,
                    )),
            )
            .child(grid)
    });

    // Dev server section
    let open_ms = m.open_ms_tickets();
    let dev_section = (!open_ms.is_empty()).then(|| {
        let mut grid = h_flex().w_full().flex_wrap().items_start().gap_3();
        for (idx, t) in open_ms.iter().enumerate() {
            grid = grid.child(render_dev_server_panel(
                idx,
                t,
                dashboard,
                profile,
                ms_state,
                dev_port_input,
                theme,
                cx,
            ));
        }
        v_flex()
            .w_full()
            .gap_2p5()
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(palette.text_main)
                            .child("dev 서버"),
                    )
                    .child(pill_badge(
                        m.branch.clone(),
                        PillTone::Neutral,
                        &palette,
                        None,
                    )),
            )
            .child(grid)
    });

    // 5-column subtask board
    let mut columns_row = HorizontalScrollRow::new("ms-subtasks-board-scroll")
        .gap(rems(0.75))
        .pb(rems(0.75));

    for (col_idx, col) in MILESTONE_COLUMNS.iter().enumerate() {
        let items = m.subtasks_for_column(col_idx);
        let col_tone = milestone_column_tone(col.id);
        let dot_color = tone_to_pill(col_tone).colors(&palette).1;
        let mut cards = v_flex().gap_2p5();
        if items.is_empty() {
            cards = cards.child(
                div()
                    .py_6()
                    .text_center()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child("없음"),
            );
        } else {
            for (item_idx, ticket) in items.iter().enumerate() {
                cards = cards.child(render_ticket_card(
                    100_000 + col_idx * 10_000 + item_idx,
                    ticket,
                    dashboard,
                    &shell.chat_state.projects,
                    &shell.board_state,
                    false,
                    false,
                    reply_input,
                    now,
                    theme,
                    cx,
                ));
            }
        }

        columns_row = columns_row.child(
            v_flex()
                .w(rems(19.0))
                .flex_shrink_0()
                .rounded_xl()
                .bg(palette.grey.s100)
                .p_3()
                .gap_3()
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .px_1()
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(div().size(rems(0.5)).rounded_full().bg(dot_color))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child(col.title),
                                ),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .font_semibold()
                                .text_color(palette.text_muted)
                                .child(items.len().to_string()),
                        ),
                )
                .child(cards),
        );
    }

    let scroll_body = v_flex()
        .id("ms-detail-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .gap_5()
        .pb_6()
        .when_some(err_msg, |col, msg| {
            col.child(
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
                            .child(msg),
                    )
                    .child(
                        Button::new("ms-err-dismiss")
                            .ghost()
                            .small()
                            .label("닫기")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.milestones_state.action_error = None;
                                this.board_state.action_error = None;
                                cx.notify();
                            })),
                    ),
            )
        })
        .when_some(notice_msg, |col, msg| {
            col.child(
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
                            .child(msg),
                    )
                    .child(
                        Button::new("ms-notice-dismiss")
                            .ghost()
                            .small()
                            .label("닫기")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.milestones_state.action_notice = None;
                                this.board_state.action_notice = None;
                                cx.notify();
                            })),
                    ),
            )
        })
        .child(summary_card)
        .when_some(ms_pr_section, |col, sec| col.child(sec))
        .when_some(dev_section, |col, sec| col.child(sec))
        .child(
            v_flex()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("하위 작업 보드"),
                )
                .child(columns_row),
        );

    v_flex()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .p_6()
        .gap_4()
        .child(top_bar)
        .child(scroll_body)
        .into_any_element()
}

fn render_done_controls(
    m: &MilestoneData,
    state: &MilestonesViewState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let busy = state.done_busy_gid.as_deref() == Some(m.gid.as_str());

    if let Some(done_at) = &m.done_at {
        let parent_gid = m.gid.clone();
        let ago = format_relative_time(done_at);
        return h_flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(pill_badge(
                format!("작업 완료 {ago}"),
                PillTone::Success,
                palette,
                None,
            ))
            .child(pill_badge(
                "하위작업 재진행 시 자동 취소",
                PillTone::Neutral,
                palette,
                None,
            ))
            .child(
                Button::new("ms-done-cancel")
                    .secondary()
                    .loading(busy)
                    .disabled(busy)
                    .label("취소")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.submit_milestone_done(&parent_gid, true, false, cx);
                    })),
            )
            .into_any_element();
    }

    if m.busy_subtasks_count > 0 {
        return h_flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                Button::new("ms-done-disabled")
                    .primary()
                    .disabled(true)
                    .label("마일스톤 작업 완료"),
            )
            .child(pill_badge(
                format!("진행 중 하위작업 {}개", m.busy_subtasks_count),
                PillTone::Warning,
                palette,
                None,
            ))
            .into_any_element();
    }

    let confirming = state.confirming_done_gid.as_deref() == Some(m.gid.as_str());
    if confirming {
        let parent_gid = m.gid.clone();
        return v_flex()
            .w_full()
            .max_w(rems(42.0))
            .gap_2p5()
            .rounded_lg()
            .border_1()
            .border_color(palette.primary_scale.s200)
            .bg(palette.primary_scale.s50)
            .p_3()
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .child(pill_badge("PR 오픈", PillTone::Info, palette, None))
                    .child(pill_badge("AI 리뷰", PillTone::Info, palette, None))
                    .child(pill_badge(
                        "staging 별도 승인",
                        PillTone::Warning,
                        palette,
                        None,
                    ))
                    .child(pill_badge(
                        "재진행 시 자동 취소",
                        PillTone::Neutral,
                        palette,
                        None,
                    )),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("ms-done-confirm")
                            .primary()
                            .loading(busy)
                            .disabled(busy)
                            .label("작업 완료")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.submit_milestone_done(&parent_gid, false, false, cx);
                            })),
                    )
                    .child(
                        Button::new("ms-done-confirm-cancel")
                            .secondary()
                            .disabled(busy)
                            .label("취소")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.milestones_state.confirming_done_gid = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element();
    }

    let parent_gid = m.gid.clone();
    Button::new("ms-done-trigger")
        .primary()
        .loading(busy)
        .disabled(busy)
        .icon(IconName::Check)
        .label("마일스톤 작업 완료")
        .on_click(cx.listener(move |this, _, _, cx| {
            this.milestones_state.confirming_done_gid = Some(parent_gid.clone());
            cx.notify();
        }))
        .into_any_element()
}

pub fn render_other_subtasks_modal(
    modal: &OtherSubtasksConflictModal,
    busy: bool,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let parent_gid = modal.parent_gid.clone();

    let mut list = v_flex().gap_1p5().max_h(rems(16.0)).overflow_y_scrollbar();
    for (idx, item) in modal.subtasks.iter().enumerate() {
        let assignees = if item.assignees.is_empty() {
            "담당자 없음".to_string()
        } else {
            item.assignees.join(", ")
        };
        let meta_text = match item.status.as_deref().filter(|s| !s.is_empty()) {
            Some(status) => format!("({assignees} · {status})"),
            None => format!("({assignees})"),
        };

        let title_el: AnyElement = if let Some(url) = item.url.clone() {
            let title = item.title.clone();
            div()
                .id(("ms-conflict-sub-link", idx))
                .cursor_pointer()
                .font_medium()
                .text_color(palette.primary)
                .on_click(move |_, _, cx| {
                    cx.open_url(&url);
                })
                .child(title)
                .into_any_element()
        } else {
            div()
                .font_medium()
                .text_color(palette.warning.s900)
                .child(item.title.clone())
                .into_any_element()
        };

        list = list.child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .text_size(text_secondary_size())
                .child("•")
                .child(title_el)
                .child(div().text_color(palette.warning.s800).child(meta_text)),
        );
    }

    div()
        .id("ms-other-subtasks-backdrop")
        .absolute()
        .inset_0()
        .bg(gpui_kit::Hsla {
            h: 0.,
            s: 0.,
            l: 0.,
            a: 0.48,
        })
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if this.milestones_state.done_busy_gid.is_none() {
                    this.milestones_state.other_subtasks_modal = None;
                    cx.notify();
                }
            }),
        )
        .child(
            v_flex()
                .id("ms-other-subtasks-dialog")
                .w(rems(34.0))
                .max_w_full()
                .gap_4()
                .rounded_xl()
                .border_1()
                .border_color(palette.warning.s300)
                .bg(palette.surface)
                .p_6()
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .text_color(palette.warning.s700)
                        .child(Icon::new(IconName::TriangleAlert).size(rems(1.25)))
                        .child(
                            div()
                                .text_base()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child(if modal.message.trim().is_empty() {
                                    format!("다른 담당자 작업 {}개 진행 중", modal.count)
                                } else {
                                    modal.message.clone()
                                }),
                        ),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(palette.text_muted)
                        .child(format!(
                            "'{}' 마일스톤에 완료되지 않은 다른 담당자(또는 tp 미추적) 하위 작업이 남아 있어요. 그래도 마일스톤 작업 완료를 진행할까요?",
                            modal.milestone_name
                        )),
                )
                .when(!modal.subtasks.is_empty(), |dlg| {
                    dlg.child(
                        div()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.warning.s200)
                            .bg(palette.warning.s50)
                            .p_3()
                            .child(list),
                    )
                })
                .child(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("ms-conflict-cancel")
                                .secondary()
                                .disabled(busy)
                                .label("취소")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.milestones_state.other_subtasks_modal = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("ms-conflict-force")
                                .primary()
                                .loading(busy)
                                .disabled(busy)
                                .label("그래도 작업 완료")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.submit_milestone_done(&parent_gid, false, true, cx);
                                })),
                        ),
                ),
        )
        .into_any_element()
}

fn dev_server_url(profile: Option<&ServerProfile>, port: u16) -> String {
    dev_server_url_for_base(profile.map(|p| p.url.as_str()), port)
}

#[allow(clippy::too_many_arguments)]
fn render_dev_server_panel(
    idx: usize,
    ticket: &Ticket,
    dashboard: &DashboardState,
    profile: Option<&ServerProfile>,
    ms_state: &MilestonesViewState,
    dev_port_input: &Entity<InputState>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let running: Option<&DevServer> = dashboard.dev_servers.iter().find(|d| d.gid == ticket.gid);
    let panel = ms_state
        .dev_panels
        .get(&ticket.gid)
        .cloned()
        .unwrap_or_default();
    let repo_label = short_milestone_repo(&ticket.gid).to_string();
    let busy = panel.busy.as_deref();

    let status_el = running.map(|d| {
        let (text, color) = if d.listening {
            ("실행 중", palette.success.s700)
        } else if d.alive {
            ("시작하는 중…", palette.text_muted)
        } else {
            ("멈췄어요", palette.danger.s700)
        };
        div()
            .text_size(text_badge_size())
            .font_semibold()
            .text_color(color)
            .child(text)
    });

    let body: AnyElement = if let Some(d) = running {
        let url_str = dev_server_url(profile, d.port);
        let gid_stop = ticket.gid.clone();
        let gid_restart = ticket.gid.clone();
        let started_ago = format_relative_time(&d.started);

        v_flex()
            .gap_2()
            .child(if d.listening {
                let open_url = url_str.clone();
                div()
                    .id(("dev-url-link", idx))
                    .cursor_pointer()
                    .text_size(text_secondary_size())
                    .font_semibold()
                    .text_color(palette.primary)
                    .on_click(move |_, _, cx| {
                        cx.open_url(&open_url);
                    })
                    .child(url_str)
                    .into_any_element()
            } else {
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child(format!(":{}", d.port))
                    .into_any_element()
            })
            .child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .font_family(theme.typography.mono_family.clone())
                    .child(format!("{} · {} 시작", d.cmd, started_ago)),
            )
            .when(!d.tail.trim().is_empty(), |col| {
                col.child(
                    div()
                        .id(("dev-tail-scroll", idx))
                        .max_h(rems(10.0))
                        .overflow_y_scrollbar()
                        .rounded_lg()
                        .bg(palette.grey.s100)
                        .p_2()
                        .font_family(theme.typography.mono_family.clone())
                        .text_size(px(11.))
                        .text_color(palette.text_main)
                        .child(d.tail.clone()),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(("dev-stop", idx))
                            .secondary()
                            .loading(busy == Some("stop"))
                            .disabled(busy.is_some())
                            .label(if d.alive { "중지" } else { "지우기" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dev_server_stop(&gid_stop, cx);
                            })),
                    )
                    .when(!d.alive, |row| {
                        row.child(
                            Button::new(("dev-restart", idx))
                                .primary()
                                .loading(busy == Some("check"))
                                .disabled(busy.is_some())
                                .label("다시 띄우기")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.dev_server_restart(&gid_restart, window, cx);
                                })),
                        )
                    }),
            )
            .into_any_element()
    } else if let Some(check) = &panel.check {
        render_dev_preflight(
            idx,
            &ticket.gid,
            check,
            &panel,
            ms_state.active_dev_port_gid.as_deref() == Some(ticket.gid.as_str()),
            dev_port_input,
            theme,
            cx,
        )
    } else {
        let gid_check = ticket.gid.clone();
        h_flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                Button::new(("dev-check-btn", idx))
                    .primary()
                    .loading(busy == Some("check"))
                    .disabled(busy.is_some())
                    .label("dev 서버 띄우기")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.dev_server_check(&gid_check, window, cx);
                    })),
            )
            .child(pill_badge(
                ".env · 포트 자동 점검",
                PillTone::Neutral,
                &palette,
                None,
            ))
            .into_any_element()
    };

    v_flex()
        .w(rems(22.0))
        .flex_grow(1.0)
        .max_w(rems(30.0))
        .gap_2p5()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child(repo_label),
                )
                .when_some(status_el, |row, el| row.child(el)),
        )
        .child(body)
        .when_some(panel.error, |card, err| {
            card.child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.danger.s700)
                    .child(err),
            )
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_dev_preflight(
    idx: usize,
    gid: &str,
    check: &DevCheck,
    panel: &DevServerPanelState,
    is_active_port_input: bool,
    dev_port_input: &Entity<InputState>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let busy = panel.busy.as_deref();
    let conflict = (!check.busy.is_empty() || check.ours).then(|| DevConflict {
        port: check.port,
        busy: check.busy.clone(),
        free: check.free.unwrap_or_else(|| check.port.saturating_add(1)),
    });

    let env_files_text = if check.env.files.is_empty() {
        "env 파일 없음".to_string()
    } else if check.env.copied.is_empty() {
        check.env.files.join(", ")
    } else {
        format!(
            "{} · 메인 체크아웃에서 복사: {}",
            check.env.files.join(", "),
            check.env.copied.join(", ")
        )
    };
    let rendered_cmd = check.cmd.replace("{port}", &check.port.to_string());
    let gid_close = gid.to_string();

    let mut col = v_flex().gap_2p5().text_size(text_badge_size());
    for note in &check.notes {
        col = col.child(div().text_color(palette.text_muted).child(note.clone()));
    }
    col = col.child(
        v_flex()
            .gap_0p5()
            .child(
                div()
                    .font_semibold()
                    .text_color(palette.text_main)
                    .child("env"),
            )
            .child(div().text_color(palette.text_muted).child(env_files_text))
            .when(!check.env.warnings.is_empty(), |env_col| {
                let mut w_col = v_flex().gap_0p5();
                for w in &check.env.warnings {
                    w_col = w_col.child(
                        div()
                            .text_color(palette.warning.s700)
                            .child(format!("⚠ {w}")),
                    );
                }
                env_col.child(w_col)
            })
            .when(
                check.env.warnings.is_empty() && !check.env.files.is_empty(),
                |env_col| {
                    env_col.child(
                        div()
                            .text_color(palette.success.s700)
                            .child(".env.example 키가 모두 채워져 있어요"),
                    )
                },
            ),
    );

    col = col.child(
        v_flex()
            .gap_0p5()
            .child(
                div()
                    .font_semibold()
                    .text_color(palette.text_main)
                    .child("명령"),
            )
            .child(
                div()
                    .font_family(theme.typography.mono_family.clone())
                    .text_color(palette.text_main)
                    .child(rendered_cmd),
            )
            .child(
                div()
                    .text_color(palette.text_muted)
                    .child(check.how.clone()),
            ),
    );

    if let Some(c) = conflict {
        let has_pid = c.busy.iter().any(|b| b.pid.is_some());
        let port_str = if is_active_port_input {
            dev_port_input.read(cx).value().trim().to_string()
        } else {
            panel.alt_port_text.clone()
        };
        let parsed_port = port_str.parse::<u16>().ok().filter(|p| *p >= 1024);

        let mut conflict_box = v_flex()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(palette.warning.s200)
            .bg(palette.warning.s50)
            .p_3()
            .child(
                div()
                    .font_semibold()
                    .text_color(palette.warning.s700)
                    .child(format!(
                        "{} 포트가 이미 열려 있어요{}",
                        c.port,
                        if check.ours {
                            " (다른 마일스톤 dev 서버)"
                        } else {
                            ""
                        }
                    )),
            );

        if !c.busy.is_empty() {
            let mut proc_list = v_flex().gap_1();
            for proc_info in &c.busy {
                let line = match proc_info.pid {
                    Some(pid) => format!("pid {pid} {}", proc_info.cmd),
                    None => proc_info.cmd.clone(),
                };
                proc_list = proc_list.child(
                    v_flex()
                        .font_family(theme.typography.mono_family.clone())
                        .text_size(px(11.))
                        .child(div().text_color(palette.text_main).child(line))
                        .when_some(proc_info.cwd.clone(), |p_col, cwd| {
                            p_col.child(div().text_color(palette.text_muted).child(cwd))
                        }),
                );
            }
            conflict_box = conflict_box.child(proc_list);
        }

        if !check.ours && has_pid {
            let gid_kill = gid.to_string();
            let port_kill = c.port;
            if panel.confirming_kill {
                let gid_cancel = gid.to_string();
                conflict_box = conflict_box.child(
                    v_flex()
                        .gap_1p5()
                        .rounded_md()
                        .border_1()
                        .border_color(palette.danger.s200)
                        .bg(palette.surface)
                        .p_2()
                        .child(
                            div()
                                .text_color(palette.text_main)
                                .child(format!(
                                    "위 프로세스를 종료하고 {} 포트에 띄워요. 그 프로세스에서 하던 작업은 사라져요.",
                                    c.port
                                )),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new(("dev-kill-confirm", idx))
                                        .danger()
                                        .loading(busy == Some("kill"))
                                        .disabled(busy.is_some())
                                        .label("종료하고 띄우기")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.dev_server_start(
                                                &gid_kill,
                                                Some(port_kill),
                                                true,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(("dev-kill-cancel", idx))
                                        .secondary()
                                        .label("취소")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(p) =
                                                this.milestones_state.dev_panels.get_mut(&gid_cancel)
                                            {
                                                p.confirming_kill = false;
                                            }
                                            cx.notify();
                                        })),
                                ),
                        ),
                );
            } else {
                let gid_ask = gid.to_string();
                conflict_box = conflict_box.child(
                    Button::new(("dev-kill-ask", idx))
                        .secondary()
                        .disabled(busy.is_some())
                        .label(format!("기존 프로세스 죽이고 {}에 띄우기", c.port))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(p) = this.milestones_state.dev_panels.get_mut(&gid_ask) {
                                p.confirming_kill = true;
                            }
                            cx.notify();
                        })),
                );
            }
        }

        let gid_alt = gid.to_string();
        let gid_focus = gid.to_string();
        let free_port = c.free;
        conflict_box = conflict_box.child(
            h_flex()
                .items_center()
                .gap_2()
                .child(if is_active_port_input {
                    div()
                        .w(rems(6.0))
                        .child(Input::new(dev_port_input).small().disabled(check.fixed))
                        .into_any_element()
                } else {
                    Button::new(("dev-port-edit", idx))
                        .secondary()
                        .disabled(check.fixed)
                        .label(if panel.alt_port_text.is_empty() {
                            free_port.to_string()
                        } else {
                            panel.alt_port_text.clone()
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus_dev_port_input(&gid_focus, free_port, window, cx);
                        }))
                        .into_any_element()
                })
                .child(
                    Button::new(("dev-alt-start", idx))
                        .primary()
                        .loading(busy == Some("start"))
                        .disabled(busy.is_some() || check.fixed || parsed_port.is_none())
                        .label("다른 포트에 띄우기")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(p) = parsed_port {
                                this.dev_server_start(&gid_alt, Some(p), false, cx);
                            }
                        })),
                ),
        );

        if check.fixed {
            conflict_box = conflict_box.child(
                div()
                    .text_color(palette.text_muted)
                    .child("dev 스크립트가 포트를 고정해서 다른 포트로는 못 띄워요. 설정 > 기본 > dev 서버 명령에 {port}를 넣으면 돼요."),
            );
        }

        col = col.child(conflict_box);
    } else {
        let gid_start = gid.to_string();
        let port_start = check.port;
        col = col.child(
            Button::new(("dev-start-btn", idx))
                .primary()
                .loading(busy == Some("start"))
                .disabled(busy.is_some())
                .label(format!("{} 포트에 띄우기", check.port))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dev_server_start(&gid_start, Some(port_start), false, cx);
                })),
        );
    }

    col = col.child(
        Button::new(("dev-preflight-close", idx))
            .ghost()
            .small()
            .label("닫기")
            .on_click(cx.listener(move |this, _, _, cx| {
                this.milestones_state.dev_panels.remove(&gid_close);
                if this.milestones_state.active_dev_port_gid.as_deref() == Some(gid_close.as_str())
                {
                    this.milestones_state.active_dev_port_gid = None;
                }
                cx.notify();
            })),
    );

    col.into_any_element()
}

fn render_loading_or_error(
    shell: &DesktopShell,
    header: Option<impl IntoElement>,
    palette: &TpPalette,
) -> AnyElement {
    let (title, detail, is_err) = match &shell.active_status_error {
        Some((tp_core::ProfileConnectionStatus::Unauthorized, msg)) => {
            ("서버 인증이 필요해요".to_string(), msg.clone(), true)
        }
        Some((tp_core::ProfileConnectionStatus::Offline, msg)) => {
            ("서버에 연결할 수 없어요".to_string(), msg.clone(), true)
        }
        _ => (
            "마일스톤 상태를 불러오는 중이에요…".to_string(),
            "활성 서버에 연결되면 마일스톤 목록이 표시돼요.".to_string(),
            false,
        ),
    };

    v_flex()
        .flex_1()
        .min_h_0()
        .p_6()
        .gap_4()
        .when_some(header, |col, h| col.child(h))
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
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_ms(ms_stages: &[(&str, Option<&str>)], total: usize, landed: usize, busy: usize) -> MilestoneData {
        let mut column_counts = [0usize; 5];
        column_counts[4] = landed;
        let subtasks = (0..total)
            .map(|i| Ticket {
                gid: format!("sub-{i}"),
                key: format!("S-{i}"),
                name: format!("Sub {i}"),
                stage: if i < landed { "done" } else { "in_progress" }.to_string(),
                ..Default::default()
            })
            .collect();
        let ms = ms_stages
            .iter()
            .enumerate()
            .map(|(i, (stage, done_at))| Ticket {
                gid: format!("ms:p:r{i}"),
                key: format!("MS-{i}"),
                name: format!("MS {i}"),
                stage: (*stage).to_string(),
                ms_done_at: done_at.map(str::to_string),
                ..Default::default()
            })
            .collect();
        MilestoneData {
            gid: "p".to_string(),
            name: "Demo".to_string(),
            url: None,
            project: Some("App".to_string()),
            branch: "milestone/p".to_string(),
            subtasks,
            ms,
            column_counts,
            finished: false,
            busy_subtasks_count: busy,
            done_at: ms_stages.iter().find_map(|(_, d)| d.map(str::to_string)),
            has_open_ms: true,
        }
    }

    #[test]
    fn empty_condition_chips_match_project_source() {
        assert_eq!(
            empty_condition_chips(Some("github"), "tp-ms"),
            vec!["GitHub", "라벨: tp-ms", "sub-issue 연결"]
        );
        assert_eq!(
            empty_condition_chips(Some("asana"), "tp-ms"),
            vec!["Asana", "태그: tp-ms", "하위 태스크 연결"]
        );
        assert_eq!(
            empty_condition_chips(Some("notion"), "tp-ms"),
            vec!["Notion", "마일스톤 DB", "관계형 행 연결"]
        );
        assert_eq!(
            empty_condition_chips(None, "tp-ms"),
            vec!["라벨·태그: tp-ms", "sub-issue·하위작업", "Notion DB"]
        );
    }

    #[test]
    fn milestone_stepper_tracks_current_phase() {
        let s1 = build_milestone_steps(&mk_ms(&[("collecting", None)], 3, 1, 2));
        assert_eq!(s1[0].2, StepState::Current);
        assert_eq!(s1[1].2, StepState::Pending);

        let s2 = build_milestone_steps(&mk_ms(&[("collecting", None)], 2, 2, 0));
        assert_eq!(s2[0].2, StepState::Done);
        assert_eq!(s2[1].2, StepState::Current);
        assert_eq!(s2[2].2, StepState::Pending);

        let s3 = build_milestone_steps(&mk_ms(&[("pr_open", Some("2026-12-30T00:00:00Z"))], 2, 2, 0));
        assert_eq!(s3[0].2, StepState::Done);
        assert_eq!(s3[1].2, StepState::Done);
        assert_eq!(s3[2].2, StepState::Current);
        assert_eq!(s3[3].2, StepState::Pending);

        let s4 = build_milestone_steps(&mk_ms(&[("reviewed", Some("2026-12-30T00:00:00Z"))], 2, 2, 0));
        assert_eq!(s4[2].2, StepState::Done);
        assert_eq!(s4[3].2, StepState::Current);

        let s_done = build_milestone_steps(&mk_ms(&[("done", Some("2026-12-30T00:00:00Z"))], 2, 2, 0));
        assert!(s_done.iter().all(|(_, _, st)| *st == StepState::Done));

        let s_skipped = build_milestone_steps(&mk_ms(&[("done", None), ("skipped", None)], 2, 2, 0));
        assert!(s_skipped.iter().all(|(_, _, st)| *st == StepState::Done));

        let s_unstarted = build_milestone_steps(&mk_ms(&[("collecting", None)], 3, 0, 0));
        assert_eq!(s_unstarted[0].2, StepState::Current);
        assert_eq!(s_unstarted[1].2, StepState::Pending);
    }
}
