use crate::board_view::tone_to_pill;
use crate::shell::{DesktopShell, DirectNavRoute};
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{
    PillTone, format_relative_time, pill_badge, text_badge_size, text_secondary_size,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, rems,
};
use tp_core::{
    OfficeCrewStatus, OfficeRepoLine, OfficeScene, OfficeTicketItem, ServerProfile,
    build_office_scene, stage_meta,
};

#[derive(Debug, Clone, Default)]
pub struct OfficeViewState {
    pub selected_ticket_gid: Option<String>,
    pub repo_filter: String,
}

impl OfficeViewState {
    pub fn reset_for_profile_switch(&mut self) {
        self.selected_ticket_gid = None;
        self.repo_filter.clear();
    }
}

pub fn render_office_view(
    shell: &DesktopShell,
    _profile: Option<&ServerProfile>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;

    let Some(ds) = shell.dashboard_state.as_ref() else {
        return v_flex()
            .flex_1()
            .p_5()
            .child(
                div()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("작업실 상태를 불러오는 중…"),
            )
            .into_any_element();
    };

    let scene: OfficeScene =
        build_office_scene(ds, shell.monitoring_state.tick_automations.as_ref());
    let st = &shell.office_state;

    let total_review: usize = scene.repo_lines.iter().map(|r| r.review.len()).sum();
    let total_milestone: usize = scene.repo_lines.iter().map(|r| r.milestone.len()).sum();
    let total_deploy: usize = scene.repo_lines.iter().map(|r| r.deploy.len()).sum();

    let header = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_xl()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("작업실"),
                )
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child("입고장의 대기 티켓이 작업대(에이전트)를 거쳐 레포별 리뷰·마일스톤·배포 파이프라인으로 흘러가는 실시간 현황이에요."),
                ),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(
                    Button::new("office-refresh")
                        .icon(IconName::RefreshCw)
                        .label("새로고침")
                        .ghost()
                        .disabled(shell.monitoring_state.tick_automations_loading)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fetch_office_automations(cx);
                        })),
                )
                .child(
                    Button::new("office-open-release")
                        .label("배포 페이지")
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_route(DirectNavRoute::Release, cx);
                        })),
                ),
        );

    // Stage summary strip
    let summary_strip = h_flex()
        .w_full()
        .flex_wrap()
        .gap_2p5()
        .child(stage_summary_card("대기 (입고장)", scene.pending.len().to_string(), PillTone::Neutral, &palette))
        .child(stage_summary_card(
            "작업 중 (에이전트)",
            if scene.max_runs > 0 {
                format!("{} / {}", scene.active_benches.len(), scene.max_runs)
            } else {
                scene.active_benches.len().to_string()
            },
            PillTone::Primary,
            &palette,
        ))
        .child(stage_summary_card("리뷰·검수", total_review.to_string(), PillTone::Info, &palette))
        .child(stage_summary_card("마일스톤", total_milestone.to_string(), PillTone::Warning, &palette))
        .child(stage_summary_card(
            if scene.release_hold {
                "배포 (보류 중)"
            } else {
                "배포"
            },
            total_deploy.to_string(),
            if scene.release_hold {
                PillTone::Warning
            } else {
                PillTone::Success
            },
            &palette,
        ));

    // Crew / automation robots status bar
    let mut crew_bar = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_2()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .px_3p5()
        .py_2p5()
        .child(
            div()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child("자동화 로봇:"),
        );
    for c in &scene.crew {
        crew_bar = crew_bar.child(render_crew_badge(c, &palette));
    }

    // Attention banner
    let attention_banner = if scene.attention.is_empty() {
        None
    } else {
        let mut bar = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_2()
            .rounded_xl()
            .border_1()
            .border_color(palette.danger.s300)
            .bg(palette.danger.s50)
            .px_3p5()
            .py_2p5()
            .child(
                div()
                    .text_sm()
                    .font_bold()
                    .text_color(palette.danger.s700)
                    .child(format!("확인 필요 {}", scene.attention.len())),
            );
        for (idx, flag) in scene.attention.iter().enumerate() {
            let gid = flag.gid.clone();
            bar = bar.child(
                Button::new(("office-flag", idx))
                    .label(format!("{} · {}", flag.key, flag.reason))
                    .small()
                    .outline()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.office_state.selected_ticket_gid = Some(gid.clone());
                        cx.notify();
                    })),
            );
        }
        Some(bar)
    };

    // Repo filter chips
    let mut repo_filter_bar = h_flex().w_full().flex_wrap().items_center().gap_2().child(
        Button::new("office-repo-all")
            .label("전체 레포")
            .small()
            .map(|b| {
                if st.repo_filter.is_empty() {
                    b.primary()
                } else {
                    b.outline()
                }
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.office_state.repo_filter.clear();
                cx.notify();
            })),
    );
    for rl in &scene.repo_lines {
        let active = st.repo_filter == rl.name;
        let rname = rl.name.clone();
        repo_filter_bar = repo_filter_bar.child(
            Button::new(SharedString::from(format!("office-repo-{}", rl.name)))
                .label(format!("{} ({})", rl.name, rl.total_active()))
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.office_state.repo_filter = rname.clone();
                    cx.notify();
                })),
        );
    }

    // Active agent benches section
    let benches_section = render_active_benches_section(&scene, st.selected_ticket_gid.as_deref(), &palette, cx);

    // Per-repo pipeline lines
    let mut lines_col = v_flex().w_full().gap_3();
    for line in &scene.repo_lines {
        if !st.repo_filter.is_empty() && line.name != st.repo_filter {
            continue;
        }
        lines_col = lines_col.child(render_repo_pipeline_card(
            line,
            st.selected_ticket_gid.as_deref(),
            &palette,
            cx,
        ));
    }

    // Pending (입고장) & Stray section
    let pending_section = render_ticket_strip_section(
        "입고장 (대기)",
        &scene.pending,
        st.selected_ticket_gid.as_deref(),
        &palette,
        cx,
    );

    let selected_item = st
        .selected_ticket_gid
        .as_deref()
        .and_then(|gid| find_office_ticket(&scene, gid));

    let mut content = v_flex()
        .id("office-view-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scrollbar()
        .p_5()
        .gap_4()
        .child(header)
        .child(summary_strip)
        .child(crew_bar)
        .when_some(attention_banner, |col, b| col.child(b))
        .when_some(selected_item, |col, item| {
            col.child(render_selected_ticket_detail(item, &palette, cx))
        })
        .child(benches_section)
        .child(repo_filter_bar)
        .child(lines_col)
        .child(pending_section);

    if !scene.stray.is_empty() {
        content = content.child(render_ticket_strip_section(
            "미등록 레포",
            &scene.stray,
            st.selected_ticket_gid.as_deref(),
            &palette,
            cx,
        ));
    }

    content.into_any_element()
}

fn find_office_ticket<'a>(scene: &'a OfficeScene, gid: &str) -> Option<&'a OfficeTicketItem> {
    scene
        .active_benches
        .iter()
        .chain(scene.pending.iter())
        .chain(scene.stray.iter())
        .chain(scene.repo_lines.iter().flat_map(|r| {
            r.working
                .iter()
                .chain(r.review.iter())
                .chain(r.milestone.iter())
                .chain(r.deploy.iter())
        }))
        .find(|it| it.gid == gid)
}

fn stage_summary_card(
    label: &str,
    value: String,
    tone: PillTone,
    palette: &TpPalette,
) -> AnyElement {
    v_flex()
        .w(rems(10.5))
        .flex_grow(1.0)
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_3()
        .gap_1()
        .child(pill_badge(label, tone, palette, None))
        .child(div().text_2xl().font_bold().text_color(palette.text_main).child(value))
        .into_any_element()
}

fn render_crew_badge(crew: &OfficeCrewStatus, palette: &TpPalette) -> AnyElement {
    let tone = match crew.status {
        "run" => PillTone::Info,
        "fail" => PillTone::Danger,
        "skip" => PillTone::Success,
        _ => PillTone::Neutral,
    };
    pill_badge(format!("{} · {}", crew.name, crew.note), tone, palette, None)
}

fn render_active_benches_section(
    scene: &OfficeScene,
    selected_gid: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut body = h_flex().w_full().flex_wrap().gap_2p5();
    if scene.active_benches.is_empty() {
        body = body.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("현재 실행 중인 에이전트 작업대가 없어요."),
        );
    } else {
        for item in &scene.active_benches {
            body = body.child(render_office_ticket_card(
                item,
                selected_gid == Some(item.gid.as_str()),
                true,
                palette,
                cx,
            ));
        }
    }

    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .gap_3()
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_sm()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child(if scene.max_runs > 0 {
                            format!(
                                "활성 작업대 ({} / {})",
                                scene.active_benches.len(),
                                scene.max_runs
                            )
                        } else {
                            format!("활성 작업대 ({})", scene.active_benches.len())
                        }),
                ),
        )
        .child(body)
        .into_any_element()
}

fn render_repo_pipeline_card(
    line: &OfficeRepoLine,
    selected_gid: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut header = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_base()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child(line.name.clone()),
                )
                .when(!line.agent.is_empty(), |r| {
                    r.child(pill_badge(line.agent.clone(), PillTone::Neutral, palette, None))
                })
                .child(pill_badge(
                    if line.train { "트레인" } else { "퀵 배송" },
                    if line.train {
                        PillTone::Info
                    } else {
                        PillTone::Neutral
                    },
                    palette,
                    None,
                )),
        );

    if !line.gates.is_empty() {
        header = header.child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(format!("검수: {}", line.gates.join(", "))),
        );
    }

    let columns = h_flex()
        .w_full()
        .items_start()
        .gap_2p5()
        .child(render_pipeline_lane(
            "작업 중",
            &line.working,
            selected_gid,
            palette,
            cx,
        ))
        .child(render_pipeline_lane(
            "리뷰·검수",
            &line.review,
            selected_gid,
            palette,
            cx,
        ))
        .child(render_pipeline_lane(
            "마일스톤",
            &line.milestone,
            selected_gid,
            palette,
            cx,
        ))
        .child(render_pipeline_lane(
            "배포",
            &line.deploy,
            selected_gid,
            palette,
            cx,
        ));

    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .gap_3()
        .child(header)
        .child(columns)
        .into_any_element()
}

fn render_pipeline_lane(
    title: &str,
    items: &[OfficeTicketItem],
    selected_gid: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut lane = v_flex()
        .flex_1()
        .min_w_0()
        .rounded_lg()
        .bg(palette.grey.s50)
        .p_2p5()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(text_badge_size())
                        .font_semibold()
                        .text_color(palette.text_muted)
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(items.len().to_string()),
                ),
        );

    if items.is_empty() {
        lane = lane.child(
            div()
                .py_2()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child("비어 있음"),
        );
    } else {
        for it in items {
            lane = lane.child(render_office_ticket_card(
                it,
                selected_gid == Some(it.gid.as_str()),
                false,
                palette,
                cx,
            ));
        }
    }
    lane.into_any_element()
}

fn render_office_ticket_card(
    item: &OfficeTicketItem,
    selected: bool,
    wide: bool,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let (st_label, st_tone) = stage_meta(&item.stage);
    let gid = item.gid.clone();

    let mut card = v_flex()
        .id(SharedString::from(format!(
            "office-ticket-{}-{}",
            if wide { "w" } else { "n" },
            item.gid
        )))
        .when(wide, |c| c.w(rems(18.0)))
        .when(!wide, |c| c.w_full())
        .cursor_pointer()
        .rounded_lg()
        .border_1()
        .border_color(if selected {
            palette.primary
        } else {
            palette.border
        })
        .bg(palette.surface)
        .hover(|s| s.bg(palette.grey.s50))
        .p_2p5()
        .gap_1()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.office_state.selected_ticket_gid =
                if this.office_state.selected_ticket_gid.as_deref() == Some(gid.as_str()) {
                    None
                } else {
                    Some(gid.clone())
                };
            cx.notify();
        }))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_1()
                .child(
                    div()
                        .text_size(text_badge_size())
                        .font_bold()
                        .text_color(palette.primary)
                        .child(item.key.clone()),
                )
                .child(pill_badge(st_label, tone_to_pill(st_tone), palette, None)),
        )
        .child(
            div()
                .text_size(text_secondary_size())
                .font_medium()
                .text_color(palette.text_main)
                .truncate()
                .child(item.name.clone()),
        );

    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(repo) = &item.repo
        && wide
    {
        meta_parts.push(repo.clone());
    }
    if let Some(num) = item.pr_number {
        meta_parts.push(format!("PR #{num}"));
    }
    if item.rework_count > 0 {
        meta_parts.push(format!("재작업 {}회", item.rework_count));
    }
    if item.checks_status != "none" {
        let lbl = match item.checks_status {
            "pass" => "체크 통과",
            "fail" => "체크 실패",
            "run" => "체크 중",
            _ => "",
        };
        if !lbl.is_empty() {
            meta_parts.push(lbl.to_string());
        }
    }
    if !meta_parts.is_empty() {
        card = card.child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(meta_parts.join(" · ")),
        );
    }
    card.into_any_element()
}

fn render_ticket_strip_section(
    title: &str,
    items: &[OfficeTicketItem],
    selected_gid: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut strip = h_flex().w_full().flex_wrap().gap_2();
    if items.is_empty() {
        strip = strip.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("없음"),
        );
    } else {
        for it in items {
            strip = strip.child(render_office_ticket_card(
                it,
                selected_gid == Some(it.gid.as_str()),
                true,
                palette,
                cx,
            ));
        }
    }

    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .gap_2p5()
        .child(
            div()
                .text_sm()
                .font_bold()
                .text_color(palette.text_main)
                .child(format!("{title} ({})", items.len())),
        )
        .child(strip)
        .into_any_element()
}

fn render_selected_ticket_detail(
    item: &OfficeTicketItem,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let (st_label, st_tone) = stage_meta(&item.stage);
    let key_for_board = item.key.clone();
    let gid_for_board = item.gid.clone();
    let pr_url = item.pr_url.clone();
    let ticket_url = item.url.clone();

    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.primary)
        .bg(palette.surface)
        .p_4()
        .gap_2()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(
                    h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .text_base()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child(format!("{} · {}", item.key, item.name)),
                        )
                        .child(pill_badge(st_label, tone_to_pill(st_tone), palette, None)),
                )
                .child(
                    h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("office-detail-board")
                                .label("보드에서 열기")
                                .primary()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_route(
                                        DirectNavRoute::Board {
                                            ticket_key: Some(key_for_board.clone()),
                                            ticket_gid: Some(gid_for_board.clone()),
                                            project_id: None,
                                        },
                                        cx,
                                    );
                                })),
                        )
                        .when_some(pr_url, |r, url| {
                            r.child(
                                Button::new("office-detail-pr")
                                    .icon(IconName::ExternalLink)
                                    .label(format!("PR #{}", item.pr_number.unwrap_or(0)))
                                    .outline()
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.open_url(&url);
                                    })),
                            )
                        })
                        .when_some(ticket_url, |r, url| {
                            r.child(
                                Button::new("office-detail-url")
                                    .icon(IconName::ExternalLink)
                                    .label("티켓 열기")
                                    .small()
                                    .ghost()
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.open_url(&url);
                                    })),
                            )
                        })
                        .child(
                            Button::new("office-detail-close")
                                .icon(IconName::Close)
                                .small()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.office_state.selected_ticket_gid = None;
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .when_some(item.ws_comment.as_ref(), |c, comment| {
            c.child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(if item.stage == "blocked" {
                        palette.danger.s700
                    } else {
                        palette.text_muted
                    })
                    .child(comment.clone()),
            )
        })
        .when_some(item.review_summary.as_ref(), |c, rev| {
            c.child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child(format!("최근 리뷰: {rev}")),
            )
        })
        .child(
            h_flex()
                .flex_wrap()
                .gap_3()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .when_some(item.repo.as_ref(), |r, repo| {
                    let wt = item
                        .worktree_name
                        .as_deref()
                        .map(|w| format!("{repo}/{w}"))
                        .unwrap_or_else(|| repo.clone());
                    r.child(format!("워크트리: {wt}"))
                })
                .when(!item.agent.is_empty(), |r| {
                    r.child(format!("에이전트: {}", item.agent))
                })
                .when_some(item.started_at.as_ref(), |r, ts| {
                    r.child(format!("시작: {}", format_relative_time(ts)))
                }),
        )
        .into_any_element()
}
