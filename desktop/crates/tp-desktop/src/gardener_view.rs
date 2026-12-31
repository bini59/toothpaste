use crate::board_view::tone_to_pill;
use crate::settings_view::GlobalSettingsSection;
use crate::shell::DesktopShell;
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{
    PendingInputSync, PillTone, format_relative_time, help_tip_badge, pill_badge,
    server_color_badge,
    text_badge_size, text_secondary_size, toggle_switch, toggle_switch_disabled,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextView;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use std::collections::{HashMap, HashSet};
use std::time::Instant;
use tp_core::{
    FINDING_CATEGORIES, GardenMode, GardenerFindingsResponse, GardenerOverviewResponse,
    GardenerProposal, GardenerProposalStatus, GardenerRun, GardenerRunLogResponse,
    GardenerRunStatus, RequestSeq, ReviewFindingStatus, ServerProfile, finding_category_label,
    format_duration_korean, format_gardener_target, format_observed_days, format_pr_label,
    format_recurrence_change, format_recurrence_rate, summarize_recurrence,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GardenerTab {
    #[default]
    Overview,
    Findings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProposalFilter {
    #[default]
    Pending,
    Approved,
    Dismissed,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FindingFilter {
    #[default]
    Open,
    Encoded,
    Wontfix,
    All,
}

impl FindingFilter {
    pub const fn as_query_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Encoded => "encoded",
            Self::Wontfix => "wontfix",
            Self::All => "all",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RepoErrorState {
    pub message: String,
    pub can_force_run: bool,
}

#[derive(Debug, Clone, Default)]
pub struct GardenerViewState {
    pub tab: GardenerTab,
    pub selected_repo: String,

    pub overview: Option<GardenerOverviewResponse>,
    pub overview_loading: bool,
    pub overview_error: Option<String>,
    pub global_busy: bool,
    pub busy_repos: HashSet<String>,
    pub repo_errors: HashMap<String, RepoErrorState>,
    pub confirm_prose_audit_repo: Option<String>,
    pub confirm_force_run_repo: Option<String>,

    // Banner / feedback
    pub notice: Option<String>,
    pub notice_ticket_key: Option<String>,
    pub notice_ticket_url: Option<String>,
    pub action_error: Option<String>,

    // Proposals
    pub proposal_filter: ProposalFilter,
    pub expanded_proposals: HashSet<i64>,
    pub focused_proposal_id: Option<i64>,
    pub confirm_approve_id: Option<i64>,
    pub dismiss_open_id: Option<i64>,
    pub dismiss_wontfix: bool,
    pub busy_proposal_id: Option<i64>,
    pub proposal_errors: HashMap<i64, String>,

    // Runs history & log
    pub runs_status_filter: Option<GardenerRunStatus>,
    pub runs: Vec<GardenerRun>,
    pub runs_total: usize,
    pub runs_loading: bool,
    pub runs_loading_more: bool,
    pub runs_request_seq: RequestSeq,
    pub runs_error: Option<String>,
    pub selected_run_log_id: Option<i64>,
    pub run_log: Option<GardenerRunLogResponse>,
    pub run_log_loading: bool,
    pub run_log_error: Option<String>,

    pub overview_retry_after: Option<Instant>,
    pub dismiss_input_sync: PendingInputSync,
    // Findings
    pub finding_status_filter: FindingFilter,
    pub finding_category_filter: String,
    pub findings_data: Option<GardenerFindingsResponse>,
    pub findings_loading: bool,
    pub findings_error: Option<String>,
    pub busy_finding_id: Option<i64>,
}

impl GardenerViewState {
    pub fn reset_for_profile_switch(&mut self) {
        *self = Self::default();
    }

    pub fn pending_proposals_count(&self) -> usize {
        self.overview
            .as_ref()
            .map(|o| o.pending_proposals_count)
            .unwrap_or(0)
    }

    pub fn has_running(&self) -> bool {
        self.overview
            .as_ref()
            .is_some_and(|ov| ov.repos.iter().any(|r| r.running_run.is_some()))
            || self
                .runs
                .iter()
                .any(|r| r.status == GardenerRunStatus::Running)
            || self
                .run_log
                .as_ref()
                .is_some_and(|log| log.run.status == GardenerRunStatus::Running)
    }

    pub fn should_auto_fetch_overview(&self, now: Instant) -> bool {
        if self.overview.is_some() || self.overview_loading {
            return false;
        }
        if self.overview_error.is_none() {
            return true;
        }
        self.overview_retry_after.is_some_and(|at| now >= at)
    }

    pub fn is_unknown_repo(&self) -> bool {
        if self.selected_repo.is_empty() {
            return false;
        }
        self.overview
            .as_ref()
            .is_some_and(|ov| !ov.repos.iter().any(|r| r.repo == self.selected_repo))
    }

    pub fn effective_repo(&self) -> &str {
        if self.is_unknown_repo() {
            ""
        } else {
            self.selected_repo.as_str()
        }
    }

    /// Focus a proposal from run history: switch to Overview tab, ensure repo/status filters
    /// include the proposal, and expand its body. Returns `true` if `selected_repo` was cleared.
    pub fn focus_proposal(&mut self, proposal_id: i64) -> bool {
        self.tab = GardenerTab::Overview;
        self.expanded_proposals.insert(proposal_id);
        self.focused_proposal_id = Some(proposal_id);
        let mut repo_changed = false;
        let target = self
            .overview
            .as_ref()
            .and_then(|ov| ov.proposals.iter().find(|p| p.id == proposal_id))
            .map(|p| (p.repo.clone(), p.status));
        if let Some((repo, status)) = target {
            if !self.selected_repo.is_empty() && !self.is_unknown_repo() && self.selected_repo != repo {
                self.selected_repo.clear();
                self.runs.clear();
                self.runs_total = 0;
                self.runs_loading_more = false;
                self.findings_data = None;
                repo_changed = true;
            }
            let target_filter = match status {
                GardenerProposalStatus::Pending => ProposalFilter::Pending,
                GardenerProposalStatus::Approved => ProposalFilter::Approved,
                GardenerProposalStatus::Dismissed => ProposalFilter::Dismissed,
            };
            if self.proposal_filter != ProposalFilter::All && self.proposal_filter != target_filter {
                self.proposal_filter = target_filter;
            }
        }
        repo_changed
    }
}

fn format_decided_meta(decided_by: Option<&str>, decided_at: Option<&str>) -> Option<String> {
    let ts = decided_at.map(str::trim).filter(|s| !s.is_empty())?;
    let by = decided_by
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("dashboard");
    Some(format!("{by} · {}", format_relative_time(ts)))
}

pub fn create_gardener_dismiss_input(
    window: &mut Window,
    cx: &mut Context<DesktopShell>,
) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder("기각 사유 (선택)"))
}

fn summary_card(
    label: &str,
    value: String,
    sub: Option<String>,
    value_color: gpui_kit::Hsla,
    palette: &TpPalette,
) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w(px(140.0))
        .gap_1()
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_3p5()
        .child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child(label.to_string()),
        )
        .child(
            div()
                .text_size(rems(1.35))
                .font_bold()
                .text_color(value_color)
                .child(value),
        )
        .when_some(sub, |col, s| {
            col.child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child(s),
            )
        })
        .into_any_element()
}

fn summary_card_clickable(
    id: &'static str,
    label: &str,
    value: String,
    sub: Option<String>,
    value_color: gpui_kit::Hsla,
    palette: &TpPalette,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let hover_border = palette.primary;
    v_flex()
        .id(id)
        .flex_1()
        .min_w(px(140.0))
        .gap_1()
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_3p5()
        .cursor_pointer()
        .hover(move |s| s.border_color(hover_border))
        .on_click(on_click)
        .child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child(label.to_string()),
        )
        .child(
            div()
                .text_size(rems(1.35))
                .font_bold()
                .text_color(value_color)
                .child(value),
        )
        .when_some(sub, |col, s| {
            col.child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child(s),
            )
        })
        .into_any_element()
}

pub fn render_gardener_view(
    shell: &DesktopShell,
    active_profile: Option<&ServerProfile>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let state = &shell.gardener_state;
    let data = state.overview.as_ref();

    let global_enabled = data.is_some_and(|d| d.global_enabled);
    let all_repos = data.map(|d| d.repos.as_slice()).unwrap_or(&[]);
    let repo_names: Vec<String> = all_repos.iter().map(|r| r.repo.clone()).collect();
    let unknown_repo = state.is_unknown_repo();
    let effective_repo = state.effective_repo();
    let active_repo_count = all_repos.iter().filter(|r| r.garden.enabled).count();
    let total_open_findings: usize = all_repos.iter().map(|r| r.open_findings_count).sum();
    let running_count = all_repos.iter().filter(|r| r.running_run.is_some()).count();
    let pending_count = data.map(|d| d.pending_proposals_count).unwrap_or(0);
    let eligible_count = data.map(|d| d.eligible_count).unwrap_or(0);
    let runs_count = data.map(|d| d.runs.len()).unwrap_or(0);

    let header = h_flex()
        .justify_between()
        .items_center()
        .flex_wrap()
        .gap_3()
        .child(
            h_flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    div()
                        .text_size(rems(1.25))
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("정원사"),
                )
                .when_some(active_profile, |row, p| {
                    row.child(server_color_badge(&p.name, p.color, &palette))
                })
                .when(data.is_some(), |row| {
                    row.child(pill_badge(
                        format!("활성 {active_repo_count}/{}", all_repos.len()),
                        if active_repo_count > 0 {
                            PillTone::Info
                        } else {
                            PillTone::Neutral
                        },
                        &palette,
                        None,
                    ))
                })
                .child(help_tip_badge(
                    "garden-page-help",
                    "레포별 반복 실수 분석, 제안 승인 게이트, 실행 기록, 리뷰 지적 현황을 관리해요.",
                    &palette,
                )),
        )
        .child(
            h_flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(toggle_switch_disabled(
                    "garden-global-toggle",
                    global_enabled,
                    data.is_none() || state.global_busy,
                    if global_enabled {
                        "전역 정원사 켜짐"
                    } else {
                        "전역 정원사 꺼짐"
                    },
                    &palette,
                    cx.listener(move |this, _, _, cx| {
                        this.toggle_gardener_global(!global_enabled, cx);
                    }),
                ))
                .when(data.is_some() && !global_enabled, |row| {
                    row.child(
                        div()
                            .id("garden-global-off-badge")
                            .tooltip(|window, cx| {
                                Tooltip::new(
                                    "전역 정원사(global.garden.enabled)가 꺼져 있어 정기 자동 분석은 돌지 않아요. 수동 분석 실행과 제안 승인/기각은 언제든 사용할 수 있어요.",
                                )
                                .build(window, cx)
                            })
                            .child(pill_badge(
                                "정기 꺼짐 · 수동 가능",
                                PillTone::Warning,
                                &palette,
                                None,
                            )),
                    )
                })
                .child(
                    Button::new("garden-global-settings-btn")
                        .icon(IconName::Settings)
                        .label("전역 설정")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_global_settings_section(GlobalSettingsSection::Garden, cx);
                        })),
                )
                .child(
                    Button::new("garden-refresh-btn")
                        .icon(IconName::RefreshCw)
                        .disabled(state.overview_loading)
                        .label("새로고침")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.refresh_gardener_all(cx);
                        })),
                ),
        );

    let summary_cards = h_flex()
        .gap_3()
        .flex_wrap()
        .child(summary_card_clickable(
            "garden-summary-pending",
            "승인 대기 제안",
            data.map(|_| pending_count.to_string())
                .unwrap_or_else(|| "-".to_string()),
            Some(
                if pending_count > 0 {
                    "검토 후 티켓 발행 필요"
                } else {
                    "대기 제안 없음"
                }
                .to_string(),
            ),
            if pending_count > 0 {
                palette.warning.s700
            } else {
                palette.text_main
            },
            &palette,
            cx.listener(|this, _, _, cx| {
                this.gardener_state.tab = GardenerTab::Overview;
                this.gardener_state.proposal_filter = ProposalFilter::Pending;
                cx.notify();
            }),
        ))
        .child(summary_card(
            "활성 레포",
            data.map(|_| format!("{active_repo_count} / {}", all_repos.len()))
                .unwrap_or_else(|| "-".to_string()),
            data.map(|_| format!("즉시 분석 조건 충족 {eligible_count}개")),
            if active_repo_count > 0 {
                palette.primary
            } else {
                palette.text_main
            },
            &palette,
        ))
        .child(summary_card_clickable(
            "garden-summary-findings",
            "열린 리뷰 지적",
            data.map(|_| total_open_findings.to_string())
                .unwrap_or_else(|| "-".to_string()),
            Some("review_findings (open)".to_string()),
            if total_open_findings > 0 {
                palette.info.s700
            } else {
                palette.text_main
            },
            &palette,
            cx.listener(|this, _, _, cx| {
                this.gardener_state.tab = GardenerTab::Findings;
                this.fetch_gardener_findings_list(cx);
                cx.notify();
            }),
        ))
        .child(summary_card(
            "실행 중",
            data.map(|_| running_count.to_string())
                .unwrap_or_else(|| "-".to_string()),
            data.map(|_| format!("최근 기록 {runs_count}건")),
            if running_count > 0 {
                palette.info.s700
            } else {
                palette.text_main
            },
            &palette,
        ));

    let tabs = h_flex()
        .flex_wrap()
        .gap_2()
        .border_b_1()
        .border_color(palette.border)
        .pb_2()
        .child(
            Button::new("garden-tab-overview")
                .when(state.tab == GardenerTab::Overview, |b| b.primary())
                .label("정원사 현황")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.gardener_state.tab = GardenerTab::Overview;
                    cx.notify();
                })),
        )
        .child(
            Button::new("garden-tab-findings")
                .when(state.tab == GardenerTab::Findings, |b| b.primary())
                .label(if data.is_some() {
                    format!("리뷰 지적 현황 ({total_open_findings})")
                } else {
                    "리뷰 지적 현황".to_string()
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.gardener_state.tab = GardenerTab::Findings;
                    this.fetch_gardener_findings_list(cx);
                    cx.notify();
                })),
        );

    let body: AnyElement = if state.overview_loading && data.is_none() {
        div()
            .p_6()
            .text_size(text_secondary_size())
            .text_color(palette.text_muted)
            .child("정원사 상태를 불러오는 중…")
            .into_any_element()
    } else if state.tab == GardenerTab::Findings {
        render_gardener_findings(shell, &repo_names, effective_repo, &palette, cx)
    } else {
        v_flex()
            .w_full()
            .min_w_0()
            .gap_5()
            .child(render_repo_controls(shell, effective_repo, &palette, cx))
            .child(render_proposals_section(
                shell,
                &repo_names,
                effective_repo,
                &palette,
                cx,
            ))
            .child(render_recurrence_section(shell, effective_repo, &palette, cx))
            .child(render_history_section(
                shell,
                &repo_names,
                effective_repo,
                &theme,
                cx,
            ))
            .into_any_element()
    };

    v_flex()
        .id("gardener-scroll-root")
        .size_full()
        .overflow_y_scrollbar()
        .p_5()
        .gap_4()
        .child(header)
        .when(unknown_repo, |col| {
            col.child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.warning.s200)
                    .bg(palette.warning.s50)
                    .px_4()
                    .py_2p5()
                    .child(
                        div()
                            .text_size(text_badge_size())
                            .text_color(palette.warning.s800)
                            .child(format!("설정에 없는 레포예요: {}", state.selected_repo)),
                    )
                    .child(
                        Button::new("garden-unknown-repo-clear")
                            .small()
                            .label("전체 레포 보기")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_gardener_repo_filter(String::new(), cx);
                            })),
                    ),
            )
        })
        .when_some(state.notice.as_ref(), |col, msg| {
            let ticket_key = state.notice_ticket_key.clone();
            let ticket_url = state.notice_ticket_url.clone();
            col.child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.success.s200)
                    .bg(palette.success.s50)
                    .px_3p5()
                    .py_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(text_secondary_size())
                                    .text_color(palette.success.s800)
                                    .child(msg.clone()),
                            )
                            .when_some(ticket_key, |row, key| {
                                if let Some(url) = ticket_url {
                                    row.child(
                                        Button::new("garden-notice-ticket")
                                            .small()
                                            .ghost()
                                            .icon(IconName::ExternalLink)
                                            .label(key)
                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                cx.open_url(&url);
                                            })),
                                    )
                                } else {
                                    row.child(pill_badge(key, PillTone::Success, &palette, None))
                                }
                            }),
                    )
                    .child(
                        Button::new("garden-notice-close")
                            .small()
                            .ghost()
                            .label("닫기")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.gardener_state.notice = None;
                                this.gardener_state.notice_ticket_key = None;
                                this.gardener_state.notice_ticket_url = None;
                                cx.notify();
                            })),
                    ),
            )
        })
        .when_some(
            state
                .action_error
                .as_ref()
                .or(state.overview_error.as_ref()),
            |col, err| {
                col.child(
                    div()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.danger.s200)
                        .bg(palette.danger.s50)
                        .px_3p5()
                        .py_2()
                        .text_size(text_secondary_size())
                        .text_color(palette.danger.s800)
                        .child(err.clone()),
                )
            },
        )
        .child(summary_cards)
        .child(tabs)
        .child(body)
        .into_any_element()
}

fn render_repo_controls(
    shell: &DesktopShell,
    effective_repo: &str,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let state = &shell.gardener_state;
    let all_repos = state
        .overview
        .as_ref()
        .map(|d| d.repos.as_slice())
        .unwrap_or(&[]);
    let visible: Vec<_> = if effective_repo.is_empty() {
        all_repos.iter().collect()
    } else {
        all_repos
            .iter()
            .filter(|r| r.repo == effective_repo)
            .collect()
    };

    let mut section = v_flex().gap_3().child(
        h_flex()
            .justify_between()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(rems(1.0))
                            .font_bold()
                            .text_color(palette.text_main)
                            .child("레포별 상태 · 제어"),
                    )
                    .child(pill_badge(
                        format!("{}개", visible.len()),
                        PillTone::Neutral,
                        palette,
                        None,
                    )),
            )
            .when(!effective_repo.is_empty(), |row| {
                row.child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(pill_badge(
                            format!("필터: {effective_repo}"),
                            PillTone::Info,
                            palette,
                            None,
                        ))
                        .child(
                            Button::new("garden-clear-repo-filter")
                                .small()
                                .label("전체 레포 보기")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_gardener_repo_filter(String::new(), cx);
                                })),
                        ),
                )
            }),
    );

    if visible.is_empty() {
        section = section.child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_5()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("등록된 레포가 없어요."),
        );
        return section.into_any_element();
    }

    for item in visible {
        let repo = item.repo.clone();
        let busy = state.busy_repos.contains(&repo);
        let running = item.running_run.is_some();
        let enabled = item.garden.enabled;
        let next_mode = match item.garden.mode {
            GardenMode::Propose => GardenMode::AutoTicket,
            GardenMode::AutoTicket => GardenMode::Propose,
        };
        let last_status = item
            .last_run
            .as_ref()
            .map(|r| r.status)
            .or(item.last_result);
        let err_state = state.repo_errors.get(&repo);
        let confirming_audit = state.confirm_prose_audit_repo.as_deref() == Some(repo.as_str());
        let confirming_force = state.confirm_force_run_repo.as_deref() == Some(repo.as_str());

        let card = v_flex()
            .w_full()
            .min_w_0()
            .gap_2p5()
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .p_4()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .justify_between()
                    .items_start()
                    .flex_wrap()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(260.0))
                            .max_w_full()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id(gpui_kit::SharedString::from(format!(
                                                "g-repo-name-{repo}"
                                            )))
                                            .cursor_pointer()
                                            .text_size(rems(0.95))
                                            .font_bold()
                                            .text_color(palette.text_main)
                                            .hover(|s| s.text_color(palette.primary))
                                            .on_click(cx.listener({
                                                let r = repo.clone();
                                                move |this, _, _, cx| {
                                                    this.set_gardener_repo_filter(r.clone(), cx);
                                                }
                                            }))
                                            .child(repo.clone()),
                                    )
                                    .child(pill_badge(
                                        if enabled { "켜짐" } else { "꺼짐" },
                                        if enabled {
                                            PillTone::Success
                                        } else {
                                            PillTone::Neutral
                                        },
                                        palette,
                                        None,
                                    ))
                                    .child(pill_badge(
                                        item.garden.mode.label(),
                                        tone_to_pill(item.garden.mode.tone()),
                                        palette,
                                        None,
                                    ))
                                    .when_some(item.running_run.as_ref(), |row, run| {
                                        row.child(pill_badge(
                                            format!("실행 중 #{}", run.id),
                                            PillTone::Info,
                                            palette,
                                            None,
                                        ))
                                    })
                                    .when(item.pending_proposals_count > 0, |row| {
                                        row.child(pill_badge(
                                            format!("대기 제안 {}건", item.pending_proposals_count),
                                            PillTone::Warning,
                                            palette,
                                            None,
                                        ))
                                    }),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_x_4()
                                    .gap_y_1()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(format!("주기 {}", item.garden.interval.label()))
                                    .child(format!(
                                        "최소 반복 {} PR",
                                        item.garden.min_occurrences_num()
                                    ))
                                    .child(format!(
                                        "최소 머지 {}건",
                                        item.garden.min_merged_prs_num()
                                    ))
                                    .child(format!("회당 최대 {}건", item.garden.max_prs_num()))
                                    .child(
                                        Button::new(gpui_kit::SharedString::from(format!(
                                            "g-repo-settings-{repo}"
                                        )))
                                        .small()
                                        .ghost()
                                        .icon(IconName::Settings)
                                        .label("상세 설정")
                                        .on_click(cx.listener({
                                            let r = repo.clone();
                                            move |this, _, window, cx| {
                                                this.open_repo_garden_settings(&r, window, cx);
                                            }
                                        })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_x_4()
                                    .gap_y_1()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(
                                        Button::new(gpui_kit::SharedString::from(format!(
                                            "g-open-findings-{repo}"
                                        )))
                                        .small()
                                        .ghost()
                                        .label(format!(
                                            "열린 리뷰 지적 {}건",
                                            item.open_findings_count
                                        ))
                                        .on_click(cx.listener({
                                            let r = repo.clone();
                                            move |this, _, _, cx| {
                                                this.gardener_state.tab = GardenerTab::Findings;
                                                this.set_gardener_repo_filter(r.clone(), cx);
                                            }
                                        })),
                                    )
                                    .child(format!("최근 머지 PR {}건", item.merged_prs_since))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child("마지막 실행:")
                                            .when_some(last_status, |r2, st| {
                                                r2.child(pill_badge(
                                                    st.label(),
                                                    tone_to_pill(st.tone()),
                                                    palette,
                                                    None,
                                                ))
                                                .when_some(item.last_run_at.as_deref(), |r3, ts| {
                                                    r3.child(format_relative_time(ts))
                                                })
                                            })
                                            .when(last_status.is_none(), |r2| r2.child("기록 없음")),
                                    ),
                            )
                            .when(
                                !item.open_gardener_tickets.is_empty()
                                    || !item.open_gardener_prs.is_empty(),
                                |col| {
                                    let mut work_row = h_flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap_1p5()
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_muted)
                                        .child("열린 정원사 작업:");
                                    for (idx, t) in item.open_gardener_tickets.iter().enumerate() {
                                        let label = if !t.key.is_empty() {
                                            t.key.clone()
                                        } else {
                                            t.gid.clone()
                                        };
                                        if let Some(url) =
                                            t.url.clone().filter(|u| !u.trim().is_empty())
                                        {
                                            work_row = work_row.child(
                                                Button::new(gpui_kit::SharedString::from(format!(
                                                    "g-open-tk-{repo}-{idx}"
                                                )))
                                                .small()
                                                .ghost()
                                                .icon(IconName::ExternalLink)
                                                .label(label)
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    cx.open_url(&url);
                                                })),
                                            );
                                        } else {
                                            work_row = work_row.child(pill_badge(
                                                label,
                                                PillTone::Warning,
                                                palette,
                                                None,
                                            ));
                                        }
                                    }
                                    for (idx, pr) in item.open_gardener_prs.iter().enumerate() {
                                        let label = format!("PR #{}", pr.number);
                                        if !pr.url.trim().is_empty() {
                                            let url = pr.url.clone();
                                            work_row = work_row.child(
                                                Button::new(gpui_kit::SharedString::from(format!(
                                                    "g-open-pr-{repo}-{idx}"
                                                )))
                                                .small()
                                                .ghost()
                                                .icon(IconName::ExternalLink)
                                                .label(label)
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    cx.open_url(&url);
                                                })),
                                            );
                                        } else {
                                            work_row = work_row.child(pill_badge(
                                                label,
                                                PillTone::Info,
                                                palette,
                                                None,
                                            ));
                                        }
                                    }
                                    col.child(work_row)
                                },
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .max_w_full()
                            .min_w_0()
                            .child(toggle_switch_disabled(
                                gpui_kit::SharedString::from(format!("g-toggle-{repo}")),
                                enabled,
                                busy,
                                if enabled { "켜짐" } else { "꺼짐" },
                                palette,
                                cx.listener({
                                    let r = repo.clone();
                                    move |this, _, _, cx| {
                                        this.patch_gardener_repo_config(
                                            r.clone(),
                                            Some(!enabled),
                                            None,
                                            cx,
                                        );
                                    }
                                }),
                            ))
                            .child(
                                Button::new(gpui_kit::SharedString::from(format!(
                                    "g-mode-{repo}"
                                )))
                                .disabled(busy)
                                .label(format!("모드: {}", item.garden.mode.label()))
                                .on_click(cx.listener({
                                    let r = repo.clone();
                                    move |this, _, _, cx| {
                                        this.patch_gardener_repo_config(
                                            r.clone(),
                                            None,
                                            Some(next_mode),
                                            cx,
                                        );
                                    }
                                })),
                            )
                            .child(
                                Button::new(gpui_kit::SharedString::from(format!(
                                    "g-run-{repo}"
                                )))
                                .primary()
                                .disabled(busy || running)
                                .label("지금 분석 실행")
                                .on_click(cx.listener({
                                    let r = repo.clone();
                                    move |this, _, _, cx| {
                                        this.trigger_gardener_manual_run(r.clone(), false, cx);
                                    }
                                })),
                            )
                            .child(if confirming_audit {
                                h_flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        Button::new(gpui_kit::SharedString::from(format!(
                                            "g-audit-ok-{repo}"
                                        )))
                                        .primary()
                                        .disabled(busy)
                                        .label("감사 티켓 발행")
                                        .on_click(cx.listener({
                                            let r = repo.clone();
                                            move |this, _, _, cx| {
                                                this.trigger_gardener_prose_audit_run(
                                                    r.clone(),
                                                    cx,
                                                );
                                            }
                                        })),
                                    )
                                    .child(
                                        Button::new(gpui_kit::SharedString::from(format!(
                                            "g-audit-cancel-{repo}"
                                        )))
                                        .ghost()
                                        .label("취소")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.gardener_state.confirm_prose_audit_repo = None;
                                            cx.notify();
                                        })),
                                    )
                                    .into_any_element()
                            } else {
                                let audit_tip = if item.garden.prose_audit {
                                    "AGENTS.md와 문서의 산문 규칙을 코드·체크로 승격하는 티켓을 발행해요"
                                } else {
                                    "레포 상세 설정에서 '수동 /no-prose 감사 허용'을 먼저 켜세요"
                                };
                                div()
                                    .id(gpui_kit::SharedString::from(format!(
                                        "g-audit-wrap-{repo}"
                                    )))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(audit_tip).build(window, cx)
                                    })
                                    .child(
                                        Button::new(gpui_kit::SharedString::from(format!(
                                            "g-audit-{repo}"
                                        )))
                                        .disabled(busy || !item.garden.prose_audit)
                                        .label("/no-prose 감사")
                                        .on_click(cx.listener({
                                            let r = repo.clone();
                                            move |this, _, _, cx| {
                                                this.gardener_state.confirm_prose_audit_repo =
                                                    Some(r.clone());
                                                cx.notify();
                                            }
                                        })),
                                    )
                                    .into_any_element()
                            }),
                    ),
            )
            .when(!item.garden.prose_audit, |col| {
                col.child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child("`/no-prose 감사`는 레포 상세 설정에서 '수동 /no-prose 감사 허용'을 먼저 켜면 사용할 수 있어요."),
                )
            })
            .when_some(err_state, |col, err| {
                col.child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .rounded_md()
                        .border_1()
                        .border_color(palette.danger.s200)
                        .bg(palette.danger.s50)
                        .px_3()
                        .py_2()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.danger.s800)
                                .child(err.message.clone()),
                        )
                        .when(err.can_force_run, |row| {
                            if confirming_force {
                                row.child(
                                    h_flex()
                                        .flex_wrap()
                                        .gap_2()
                                        .child(
                                            Button::new(gpui_kit::SharedString::from(format!(
                                                "g-force-ok-{repo}"
                                            )))
                                            .danger()
                                            .disabled(busy || running)
                                            .label("강제 실행 확인")
                                            .on_click(cx.listener({
                                                let r = repo.clone();
                                                move |this, _, _, cx| {
                                                    this.trigger_gardener_manual_run(
                                                        r.clone(),
                                                        true,
                                                        cx,
                                                    );
                                                }
                                            })),
                                        )
                                        .child(
                                            Button::new(gpui_kit::SharedString::from(format!(
                                                "g-force-cancel-{repo}"
                                            )))
                                            .ghost()
                                            .label("취소")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.gardener_state.confirm_force_run_repo = None;
                                                cx.notify();
                                            })),
                                        ),
                                )
                            } else {
                                row.child(
                                    Button::new(gpui_kit::SharedString::from(format!(
                                        "g-force-{repo}"
                                    )))
                                    .disabled(busy || running)
                                    .label("강제 실행")
                                    .on_click(cx.listener({
                                        let r = repo.clone();
                                        move |this, _, _, cx| {
                                            this.gardener_state.confirm_force_run_repo =
                                                Some(r.clone());
                                            cx.notify();
                                        }
                                    })),
                                )
                            }
                        }),
                )
            });

        section = section.child(card);
    }

    section.into_any_element()
}

fn render_proposals_section(
    shell: &DesktopShell,
    repo_names: &[String],
    effective_repo: &str,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let state = &shell.gardener_state;
    let all_proposals = state
        .overview
        .as_ref()
        .map(|d| d.proposals.as_slice())
        .unwrap_or(&[]);
    let repo_matched: Vec<_> = if effective_repo.is_empty() {
        all_proposals.iter().collect()
    } else {
        all_proposals
            .iter()
            .filter(|p| p.repo == effective_repo)
            .collect()
    };

    let c_pending = repo_matched
        .iter()
        .filter(|p| p.status == GardenerProposalStatus::Pending)
        .count();
    let c_approved = repo_matched
        .iter()
        .filter(|p| p.status == GardenerProposalStatus::Approved)
        .count();
    let c_dismissed = repo_matched
        .iter()
        .filter(|p| p.status == GardenerProposalStatus::Dismissed)
        .count();
    let c_all = repo_matched.len();

    let visible: Vec<_> = match state.proposal_filter {
        ProposalFilter::Pending => repo_matched
            .into_iter()
            .filter(|p| p.status == GardenerProposalStatus::Pending)
            .collect(),
        ProposalFilter::Approved => repo_matched
            .into_iter()
            .filter(|p| p.status == GardenerProposalStatus::Approved)
            .collect(),
        ProposalFilter::Dismissed => repo_matched
            .into_iter()
            .filter(|p| p.status == GardenerProposalStatus::Dismissed)
            .collect(),
        ProposalFilter::All => repo_matched,
    };

    let filter_bar = h_flex()
        .flex_wrap()
        .gap_2()
        .child(
            Button::new("gp-filter-pending")
                .small()
                .when(state.proposal_filter == ProposalFilter::Pending, |b| {
                    b.primary()
                })
                .label(format!("승인 대기 {c_pending}"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.gardener_state.proposal_filter = ProposalFilter::Pending;
                    cx.notify();
                })),
        )
        .child(
            Button::new("gp-filter-approved")
                .small()
                .when(state.proposal_filter == ProposalFilter::Approved, |b| {
                    b.primary()
                })
                .label(format!("발행됨 {c_approved}"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.gardener_state.proposal_filter = ProposalFilter::Approved;
                    cx.notify();
                })),
        )
        .child(
            Button::new("gp-filter-dismissed")
                .small()
                .when(state.proposal_filter == ProposalFilter::Dismissed, |b| {
                    b.primary()
                })
                .label(format!("기각됨 {c_dismissed}"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.gardener_state.proposal_filter = ProposalFilter::Dismissed;
                    cx.notify();
                })),
        )
        .child(
            Button::new("gp-filter-all")
                .small()
                .when(state.proposal_filter == ProposalFilter::All, |b| {
                    b.primary()
                })
                .label(format!("전체 {c_all}"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.gardener_state.proposal_filter = ProposalFilter::All;
                    cx.notify();
                })),
        );

    let mut section = v_flex().gap_3().child(
        h_flex()
            .justify_between()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(rems(1.0))
                            .font_bold()
                            .text_color(palette.text_main)
                            .child("승인 대기 제안"),
                    )
                    .child(pill_badge(
                        format!("{c_pending}건"),
                        if c_pending > 0 {
                            PillTone::Warning
                        } else {
                            PillTone::Neutral
                        },
                        palette,
                        None,
                    ))
                    .child(help_tip_badge(
                        "garden-proposals-help",
                        "propose 모드에서 정원사가 등록한 구조적 강제 장치 제안이에요. 승인하면 티켓이 발행됩니다.",
                        palette,
                    )),
            )
            .child(filter_bar),
    );

    if repo_names.len() > 1 {
        let mut r_chips = h_flex().flex_wrap().gap_2().child(
            Button::new("gp-repo-all")
                .small()
                .when(effective_repo.is_empty(), |b| b.primary())
                .label("전체 레포")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_gardener_repo_filter(String::new(), cx);
                })),
        );
        for (idx, r) in repo_names.iter().enumerate() {
            let repo = r.clone();
            r_chips = r_chips.child(
                Button::new(gpui_kit::SharedString::from(format!("gp-repo-{idx}")))
                    .small()
                    .when(effective_repo == r.as_str(), |b| b.primary())
                    .label(r.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_gardener_repo_filter(repo.clone(), cx);
                    })),
            );
        }
        section = section.child(r_chips);
    }

    if visible.is_empty() {
        section = section.child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_5()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child(if state.proposal_filter == ProposalFilter::Pending {
                    "승인 대기 중인 정원사 제안이 없어요."
                } else {
                    "조건에 맞는 정원사 제안이 없어요."
                }),
        );
        return section.into_any_element();
    }

    for p in visible {
        let pid = p.id;
        let busy = state.busy_proposal_id == Some(pid);
        let expanded = state.expanded_proposals.contains(&pid);
        let is_long = p.body.chars().count() > 360 || p.body.lines().count() > 7;
        let preview_body = if is_long && !expanded {
            let lines: Vec<&str> = p.body.lines().take(7).collect();
            let joined = lines.join("\n");
            let truncated: String = joined.chars().take(360).collect();
            format!("{truncated}…")
        } else {
            p.body.clone()
        };
        let target = format_gardener_target(&p.path, &p.symbol);
        let confirming_approve = state.confirm_approve_id == Some(pid);
        let dismiss_open = state.dismiss_open_id == Some(pid);
        let finding_count = p.finding_ids.len();
        let card_err = state.proposal_errors.get(&pid);
        let focused = state.focused_proposal_id == Some(pid);
        let decided_meta = format_decided_meta(p.decided_by.as_deref(), p.decided_at.as_deref());

        let card = v_flex()
            .w_full()
            .min_w_0()
            .gap_2p5()
            .rounded_lg()
            .border_1()
            .border_color(if focused {
                palette.primary
            } else {
                palette.border
            })
            .bg(palette.surface)
            .p_4()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .justify_between()
                    .items_start()
                    .flex_wrap()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(text_badge_size())
                                            .font_semibold()
                                            .text_color(palette.text_muted)
                                            .child(format!("#{pid}")),
                                    )
                                    .child(
                                        div()
                                            .text_size(text_badge_size())
                                            .font_semibold()
                                            .text_color(palette.primary)
                                            .child(p.repo.clone()),
                                    )
                                    .child(pill_badge(
                                        p.status.label(),
                                        tone_to_pill(p.status.tone()),
                                        palette,
                                        None,
                                    ))
                                    .when(!p.category.is_empty(), |row| {
                                        row.child(pill_badge(
                                            finding_category_label(&p.category),
                                            PillTone::Neutral,
                                            palette,
                                            None,
                                        ))
                                    })
                                    .when(p.pr_count > 0, |row| {
                                        row.child(pill_badge(
                                            format!("근거 PR {}건", p.pr_count),
                                            PillTone::Info,
                                            palette,
                                            None,
                                        ))
                                    })
                                    .when(finding_count > 0, |row| {
                                        row.child(pill_badge(
                                            format!("지적 {finding_count}건"),
                                            PillTone::Neutral,
                                            palette,
                                            None,
                                        ))
                                    })
                                    .child(
                                        div()
                                            .text_size(text_badge_size())
                                            .text_color(palette.text_muted)
                                            .child(format_relative_time(&p.created_at)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(rems(0.95))
                                    .font_bold()
                                    .text_color(palette.text_main)
                                    .child(p.title.clone()),
                            )
                            .when(target != "-", |col| {
                                col.child(
                                    div()
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_muted)
                                        .child(format!("대상: {target}")),
                                )
                            })
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(palette.border)
                                    .bg(palette.grey.s50)
                                    .p_3()
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_size(text_badge_size())
                                            .text_color(palette.text_main)
                                            .child(
                                                TextView::markdown(
                                                    gpui_kit::SharedString::from(format!(
                                                        "gp-body-{pid}-{expanded}"
                                                    )),
                                                    preview_body,
                                                )
                                                .selectable(true),
                                            ),
                                    )
                                    .when(is_long, |c| {
                                        c.child(
                                            Button::new(gpui_kit::SharedString::from(format!(
                                                "gp-expand-{pid}"
                                            )))
                                            .small()
                                            .ghost()
                                            .label(if expanded {
                                                "본문 접기"
                                            } else {
                                                "본문 전체 보기"
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !this.gardener_state.expanded_proposals.remove(&pid)
                                                {
                                                    this.gardener_state
                                                        .expanded_proposals
                                                        .insert(pid);
                                                }
                                                cx.notify();
                                            })),
                                        )
                                    }),
                            )
                            .when(p.status == GardenerProposalStatus::Approved, |col| {
                                let ticket_url = p.ticket_url.clone().filter(|u| !u.trim().is_empty());
                                let ticket_key = p.ticket_key.clone().filter(|k| !k.trim().is_empty());
                                let has_ticket = ticket_url.is_some() || ticket_key.is_some();
                                let meta = decided_meta.clone();
                                if has_ticket || meta.is_some() {
                                    col.child(
                                        h_flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap_1p5()
                                            .text_size(text_badge_size())
                                            .text_color(palette.success.s700)
                                            .when(has_ticket, |row| row.child("발행된 티켓:"))
                                            .when_some(ticket_url, |row, url| {
                                                let label = ticket_key
                                                    .clone()
                                                    .unwrap_or_else(|| url.clone());
                                                row.child(
                                                    Button::new(gpui_kit::SharedString::from(
                                                        format!("gp-ticket-{pid}"),
                                                    ))
                                                    .small()
                                                    .ghost()
                                                    .icon(IconName::ExternalLink)
                                                    .label(label)
                                                    .on_click(cx.listener(move |_, _, _, cx| {
                                                        cx.open_url(&url);
                                                    })),
                                                )
                                            })
                                            .when(
                                                p.ticket_url
                                                    .as_deref()
                                                    .is_none_or(|u| u.trim().is_empty()),
                                                |row| {
                                                    row.when_some(ticket_key, |r2, key| {
                                                        r2.child(
                                                            div().font_semibold().child(key),
                                                        )
                                                    })
                                                },
                                            )
                                            .when_some(meta, |row, m| {
                                                let text = if has_ticket {
                                                    format!("· {m}")
                                                } else {
                                                    m
                                                };
                                                row.child(
                                                    div()
                                                        .text_color(palette.text_muted)
                                                        .child(text),
                                                )
                                            }),
                                    )
                                } else {
                                    col
                                }
                            })
                            .when(p.status == GardenerProposalStatus::Dismissed, |col| {
                                let meta = decided_meta.clone();
                                col.child(
                                    h_flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap_1p5()
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_muted)
                                        .child(match p.dismiss_reason.as_deref() {
                                            Some(r) if !r.trim().is_empty() => {
                                                format!("기각됨: {r}")
                                            }
                                            _ => "기각됨".to_string(),
                                        })
                                        .when_some(meta, |row, m| row.child(format!("· {m}"))),
                                )
                            }),
                    )
                    .when(p.status == GardenerProposalStatus::Pending, |row| {
                        row.child(
                            v_flex()
                                .flex_shrink_0()
                                .gap_2()
                                .min_w(px(210.0))
                                .child(
                                    h_flex()
                                        .flex_wrap()
                                        .gap_2()
                                        .child(if confirming_approve {
                                            h_flex()
                                                .flex_wrap()
                                                .gap_2()
                                                .child(
                                                    Button::new(gpui_kit::SharedString::from(
                                                        format!("gp-approve-ok-{pid}"),
                                                    ))
                                                    .primary()
                                                    .disabled(busy)
                                                    .label("발행 확인")
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.approve_gardener_proposal_id(
                                                                pid, cx,
                                                            );
                                                        },
                                                    )),
                                                )
                                                .child(
                                                    Button::new(gpui_kit::SharedString::from(
                                                        format!("gp-approve-cancel-{pid}"),
                                                    ))
                                                    .ghost()
                                                    .label("취소")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.gardener_state.confirm_approve_id =
                                                            None;
                                                        cx.notify();
                                                    })),
                                                )
                                                .into_any_element()
                                        } else {
                                            Button::new(gpui_kit::SharedString::from(format!(
                                                "gp-approve-{pid}"
                                            )))
                                            .primary()
                                            .disabled(busy)
                                            .label("티켓 발행")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.gardener_state.confirm_approve_id = Some(pid);
                                                this.gardener_state.dismiss_open_id = None;
                                                cx.notify();
                                            }))
                                            .into_any_element()
                                        })
                                        .child(
                                            Button::new(gpui_kit::SharedString::from(format!(
                                                "gp-dismiss-{pid}"
                                            )))
                                            .disabled(busy)
                                            .label("기각")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if this.gardener_state.dismiss_open_id == Some(pid)
                                                {
                                                    this.gardener_state.dismiss_open_id = None;
                                                } else {
                                                    this.gardener_state.dismiss_open_id = Some(pid);
                                                    this.gardener_state.confirm_approve_id = None;
                                                    this.gardener_state.dismiss_wontfix = false;
                                                    this.gardener_dismiss_input.update(
                                                        cx,
                                                        |s, cx| s.set_value("", window, cx),
                                                    );
                                                }
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .when(dismiss_open, |col| {
                                    col.child(
                                        v_flex()
                                            .gap_2()
                                            .rounded_md()
                                            .border_1()
                                            .border_color(palette.border)
                                            .bg(palette.grey.s50)
                                            .p_2p5()
                                            .child(Input::new(&shell.gardener_dismiss_input))
                                            .when(finding_count > 0, |c| {
                                                c.child(toggle_switch(
                                                    gpui_kit::SharedString::from(format!(
                                                        "gp-wontfix-{pid}"
                                                    )),
                                                    state.dismiss_wontfix,
                                                    format!("연결 지적 {finding_count}건도 wontfix"),
                                                    palette,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.gardener_state.dismiss_wontfix =
                                                            !this.gardener_state.dismiss_wontfix;
                                                        cx.notify();
                                                    }),
                                                ))
                                            })
                                            .child(
                                                h_flex()
                                                    .flex_wrap()
                                                    .gap_2()
                                                    .child(
                                                        Button::new(gpui_kit::SharedString::from(
                                                            format!("gp-dismiss-ok-{pid}"),
                                                        ))
                                                        .danger()
                                                        .disabled(busy)
                                                        .label("기각 확인")
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                let reason = this
                                                                    .gardener_dismiss_input
                                                                    .read(cx)
                                                                    .value()
                                                                    .trim()
                                                                    .to_string();
                                                                let wontfix = finding_count > 0
                                                                    && this
                                                                        .gardener_state
                                                                        .dismiss_wontfix;
                                                                this.dismiss_gardener_proposal_id(
                                                                    pid, reason, wontfix, window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                    )
                                                    .child(
                                                        Button::new(gpui_kit::SharedString::from(
                                                            format!("gp-dismiss-cancel-{pid}"),
                                                        ))
                                                        .ghost()
                                                        .label("취소")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.gardener_state.dismiss_open_id =
                                                                None;
                                                            cx.notify();
                                                        })),
                                                    ),
                                            ),
                                    )
                                }),
                        )
                    }),
            )
            .when_some(card_err, |col, err| {
                col.child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.danger.s700)
                        .child(err.clone()),
                )
            });

        section = section.child(card);
    }

    section.into_any_element()
}

fn render_recurrence_section(
    shell: &DesktopShell,
    effective_repo: &str,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let state = &shell.gardener_state;
    let raw_rec = state.overview.as_ref().and_then(|d| d.recurrence.as_ref());
    let window_days = raw_rec.map(|r| r.window_days).unwrap_or(30);
    let view = if effective_repo.is_empty() {
        raw_rec
            .cloned()
            .unwrap_or_else(|| summarize_recurrence(Vec::new(), window_days))
    } else {
        let filtered = raw_rec
            .map(|r| {
                r.tickets
                    .iter()
                    .filter(|t| t.repo == effective_repo)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        summarize_recurrence(filtered, window_days)
    };

    let mut section = v_flex().gap_3().child(
        h_flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(rems(1.0))
                    .font_bold()
                    .text_color(palette.text_main)
                    .child("재발률 추적"),
            )
            .child(pill_badge(
                format!("전후 {window_days}일"),
                PillTone::Neutral,
                palette,
                None,
            ))
            .child(help_tip_badge(
                "garden-recurrence-help",
                format!(
                    "완료된 정원사 티켓(제안 승인·자동 발행) 기준으로 완료 전후 {window_days}일간 같은 유형(category)의 review_findings 재발 추이를 집계해요."
                ),
                palette,
            )),
    );

    if view.tickets.is_empty() {
        return section
            .child(
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_5()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child("아직 완료된 정원사 티켓이 없어 전후 재발 비교를 계산할 수 없어요."),
            )
            .into_any_element();
    }

    let s = &view.summary;
    let change_color = match s.change_pct {
        Some(v) if v < 0.0 => palette.success.s700,
        Some(v) if v > 0.0 => palette.danger.s700,
        _ => palette.text_main,
    };

    section = section.child(
        h_flex()
            .gap_3()
            .flex_wrap()
            .child(summary_card(
                "완료된 정원사 티켓",
                format!("{}건", s.completed_tickets),
                Some(format!(
                    "재발 없음 {} · 개선 {}",
                    s.no_recurrence_count, s.improved_count
                )),
                palette.text_main,
                palette,
            ))
            .child(summary_card(
                &format!("완료 전 지적 ({window_days}일)"),
                format!("{}건", s.before_findings),
                Some(format!("PR {}개", s.before_prs)),
                palette.text_main,
                palette,
            ))
            .child(summary_card(
                &format!("완료 후 지적 ({window_days}일)"),
                format!("{}건", s.after_findings),
                Some(format!("PR {}개 · 재발 티켓 {}건", s.after_prs, s.recurred_count)),
                palette.text_main,
                palette,
            ))
            .child(summary_card(
                "지적 변화율",
                format_recurrence_change(s.change_pct),
                Some(format!("{} → {}건", s.before_findings, s.after_findings)),
                change_color,
                palette,
            )),
    );

    if !view.categories.is_empty() {
        let mut cat_row = h_flex().flex_wrap().gap_2();
        for cat in &view.categories {
            let tone = if cat.after_findings == 0
                || cat.change_pct.is_some_and(|v| v < 0.0)
            {
                PillTone::Success
            } else if cat.change_pct.is_some_and(|v| v > 0.0) {
                PillTone::Danger
            } else {
                PillTone::Warning
            };
            cat_row = cat_row.child(pill_badge(
                format!(
                    "{} {}→{} ({})",
                    finding_category_label(&cat.category),
                    cat.before_findings,
                    cat.after_findings,
                    format_recurrence_change(cat.change_pct)
                ),
                tone,
                palette,
                None,
            ));
        }
        section = section.child(
            v_flex()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_3()
                .child(
                    div()
                        .text_size(text_badge_size())
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("카테고리별 재발 요약"),
                )
                .child(cat_row),
        );
    }

    let mut rows = v_flex().w_full().min_w_0().gap_2();
    for (idx, item) in view.tickets.iter().enumerate() {
        let key_label = item
            .ticket_key
            .clone()
            .filter(|k| !k.trim().is_empty())
            .or_else(|| item.ticket_gid.clone().filter(|g| !g.trim().is_empty()))
            .unwrap_or_else(|| {
                item.proposal_id
                    .map(|id| format!("제안 #{id}"))
                    .unwrap_or_else(|| "자동 티켓".to_string())
            });
        let ticket_url = item.ticket_url.clone().filter(|u| !u.trim().is_empty());
        let source_badge = match item.proposal_id {
            Some(pid) => pill_badge(format!("제안 #{pid}"), PillTone::Info, palette, None),
            None => pill_badge("자동 티켓", PillTone::Neutral, palette, None),
        };
        rows = rows.child(
            h_flex()
                .w_full()
                .min_w_0()
                .justify_between()
                .items_center()
                .flex_wrap()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .px_3p5()
                .py_2p5()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .items_center()
                                .flex_wrap()
                                .gap_2()
                                .child(if let Some(url) = ticket_url {
                                    Button::new(gpui_kit::SharedString::from(format!(
                                        "gr-ticket-{idx}"
                                    )))
                                    .small()
                                    .ghost()
                                    .icon(IconName::ExternalLink)
                                    .label(key_label)
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.open_url(&url);
                                    }))
                                    .into_any_element()
                                } else {
                                    div()
                                        .text_size(text_badge_size())
                                        .font_bold()
                                        .text_color(palette.primary)
                                        .child(key_label)
                                        .into_any_element()
                                })
                                .child(source_badge)
                                .child(
                                    div()
                                        .text_size(text_secondary_size())
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child(item.title.clone()),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(item.repo.clone())
                                .child(finding_category_label(&item.category).to_string())
                                .child(format!(
                                    "관찰 {} / {}일",
                                    format_observed_days(item.observed_after_days),
                                    item.window_days
                                )),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_3()
                        .text_size(text_badge_size())
                        .child(format!(
                            "전 {}건 ({}) → 후 {}건 ({})",
                            item.before_findings,
                            format_recurrence_rate(item.before_rate),
                            item.after_findings,
                            format_recurrence_rate(item.after_rate),
                        ))
                        .child(pill_badge(
                            format!(
                                "{} · {}",
                                item.status.label(),
                                format_recurrence_change(item.change_pct)
                            ),
                            tone_to_pill(item.status.tone()),
                            palette,
                            None,
                        )),
                ),
        );
    }

    section.child(rows).into_any_element()
}

fn render_run_log_panel(
    sel_id: i64,
    fallback_status: Option<GardenerRunStatus>,
    state: &GardenerViewState,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let mono_family = theme.typography.mono_family.clone();
    let run_status = state
        .run_log
        .as_ref()
        .map(|l| l.run.status)
        .or(fallback_status);
    let log_path = state
        .run_log
        .as_ref()
        .and_then(|l| l.log_tail.log_path.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    v_flex()
        .w_full()
        .min_w_0()
        .gap_2p5()
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .justify_between()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(rems(0.9))
                                .font_bold()
                                .text_color(palette.text_main)
                                .child(format!("실행 #{sel_id} 로그")),
                        )
                        .when_some(run_status, |row, st| {
                            row.child(pill_badge(
                                st.label(),
                                tone_to_pill(st.tone()),
                                palette,
                                None,
                            ))
                        })
                        .when_some(
                            state.run_log.as_ref().filter(|l| l.log_tail.truncated),
                            |row, _| {
                                row.child(pill_badge(
                                    "마지막 일부 표시",
                                    PillTone::Warning,
                                    palette,
                                    None,
                                ))
                            },
                        )
                        .when_some(log_path, |row, path| {
                            row.child(
                                div()
                                    .max_w(px(320.0))
                                    .truncate()
                                    .font_family(mono_family.clone())
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(path),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("gh-log-refresh")
                                .small()
                                .disabled(state.run_log_loading)
                                .label("새로고침")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_gardener_run_log(sel_id, cx);
                                })),
                        )
                        .child(
                            Button::new("gh-log-close")
                                .small()
                                .ghost()
                                .label("닫기")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.gardener_state.selected_run_log_id = None;
                                    this.gardener_state.run_log = None;
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(if state.run_log_loading && state.run_log.is_none() {
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child("실행 로그를 불러오는 중…")
                .into_any_element()
        } else if let Some(err) = &state.run_log_error {
            div()
                .text_size(text_badge_size())
                .text_color(palette.danger.s700)
                .child(err.clone())
                .into_any_element()
        } else if let Some(log) = &state.run_log {
            let tail = &log.log_tail;
            if tail.stdout.is_empty() && tail.stderr.is_empty() {
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child("기록된 실행 로그가 없어요.")
                    .into_any_element()
            } else {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .when(!tail.stdout.is_empty(), |col| {
                        let header_label = if tail.stdout_truncated {
                            "stdout (일부 잘림)"
                        } else {
                            "stdout"
                        };
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .font_semibold()
                                        .text_color(palette.text_muted)
                                        .child(header_label),
                                )
                                .child(
                                    div()
                                        .id(("gh-log-stdout", sel_id as usize))
                                        .w_full()
                                        .min_w_0()
                                        .max_h(rems(24.0))
                                        .overflow_y_scrollbar()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(palette.border)
                                        .bg(palette.grey.s50)
                                        .p_3()
                                        .font_family(mono_family.clone())
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_main)
                                        .child(tail.stdout.clone()),
                                ),
                        )
                    })
                    .when(!tail.stderr.is_empty(), |col| {
                        let header_label = if tail.stderr_truncated {
                            "stderr (일부 잘림)"
                        } else {
                            "stderr"
                        };
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .font_semibold()
                                        .text_color(palette.danger.s700)
                                        .child(header_label),
                                )
                                .child(
                                    div()
                                        .id(("gh-log-stderr", sel_id as usize))
                                        .w_full()
                                        .min_w_0()
                                        .max_h(rems(24.0))
                                        .overflow_y_scrollbar()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(palette.danger.s200)
                                        .bg(palette.danger.s50)
                                        .p_3()
                                        .font_family(mono_family.clone())
                                        .text_size(text_badge_size())
                                        .text_color(palette.danger.s800)
                                        .child(tail.stderr.clone()),
                                ),
                        )
                    })
                    .into_any_element()
            }
        } else {
            div().into_any_element()
        })
        .into_any_element()
}

fn render_history_section(
    shell: &DesktopShell,
    repo_names: &[String],
    effective_repo: &str,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let state = &shell.gardener_state;
    let fallback_runs: Vec<GardenerRun> = if state.runs_status_filter.is_none() {
        state
            .overview
            .as_ref()
            .map(|d| {
                d.runs
                    .iter()
                    .filter(|r| effective_repo.is_empty() || r.repo == effective_repo)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let using_fetched_runs = !state.runs.is_empty() || state.runs_status_filter.is_some();
    let runs: &[GardenerRun] = if using_fetched_runs {
        &state.runs
    } else {
        &fallback_runs
    };
    let total_runs = if using_fetched_runs {
        state.runs_total.max(runs.len())
    } else {
        runs.len()
    };

    let all_proposals: &[GardenerProposal] = state
        .overview
        .as_ref()
        .map(|d| d.proposals.as_slice())
        .unwrap_or(&[]);
    let proposal_by_id: HashMap<i64, &GardenerProposal> =
        all_proposals.iter().map(|p| (p.id, p)).collect();
    let mut ticket_url_by_key: HashMap<&str, &str> = HashMap::new();
    for p in all_proposals {
        if let (Some(k), Some(u)) = (
            p.ticket_key.as_deref().filter(|s| !s.trim().is_empty()),
            p.ticket_url.as_deref().filter(|s| !s.trim().is_empty()),
        ) {
            ticket_url_by_key.insert(k, u);
        }
    }
    if let Some(ov) = state.overview.as_ref() {
        for repo_st in &ov.repos {
            for tk in &repo_st.open_gardener_tickets {
                if !tk.key.trim().is_empty()
                    && let Some(u) = tk.url.as_deref().filter(|s| !s.trim().is_empty())
                {
                    ticket_url_by_key.entry(tk.key.as_str()).or_insert(u);
                }
            }
        }
        if let Some(rec) = ov.recurrence.as_ref() {
            for tk in &rec.tickets {
                if let (Some(k), Some(u)) = (
                    tk.ticket_key.as_deref().filter(|s| !s.trim().is_empty()),
                    tk.ticket_url.as_deref().filter(|s| !s.trim().is_empty()),
                ) {
                    ticket_url_by_key.entry(k).or_insert(u);
                }
            }
        }
    }

    let mut status_row = h_flex().items_center().flex_wrap().gap_2().child(
        Button::new("gh-st-all")
            .small()
            .when(state.runs_status_filter.is_none(), |b| b.primary())
            .label("전체 상태")
            .on_click(cx.listener(|this, _, _, cx| {
                this.gardener_state.runs_status_filter = None;
                this.gardener_state.runs.clear();
                this.gardener_state.runs_total = 0;
                this.gardener_state.runs_loading_more = false;
                this.fetch_gardener_runs_list(cx);
            })),
    );
    for st in GardenerRunStatus::ALL {
        status_row = status_row.child(
            Button::new(gpui_kit::SharedString::from(format!("gh-st-{}", st.as_str())))
                .small()
                .when(state.runs_status_filter == Some(st), |b| b.primary())
                .label(st.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.gardener_state.runs_status_filter = Some(st);
                    this.gardener_state.runs.clear();
                    this.gardener_state.runs_total = 0;
                    this.gardener_state.runs_loading_more = false;
                    this.fetch_gardener_runs_list(cx);
                })),
        );
    }
    let mut section = v_flex().w_full().min_w_0().gap_3().child(
        h_flex()
            .justify_between()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(rems(1.0))
                            .font_bold()
                            .text_color(palette.text_main)
                            .child("레포별 실행 기록"),
                    )
                    .child(pill_badge(
                        format!("총 {total_runs}건"),
                        PillTone::Neutral,
                        palette,
                        None,
                    )),
            )
            .child(status_row),
    );

    if repo_names.len() > 1 {
        let mut r_chips = h_flex().flex_wrap().gap_2().child(
            Button::new("gh-repo-all")
                .small()
                .when(effective_repo.is_empty(), |b| b.primary())
                .label("전체 레포")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_gardener_repo_filter(String::new(), cx);
                })),
        );
        for (idx, r) in repo_names.iter().enumerate() {
            let repo = r.clone();
            r_chips = r_chips.child(
                Button::new(gpui_kit::SharedString::from(format!("gh-repo-{idx}")))
                    .small()
                    .when(effective_repo == r.as_str(), |b| b.primary())
                    .label(r.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_gardener_repo_filter(repo.clone(), cx);
                    })),
            );
        }
        section = section.child(r_chips);
    }

    if let Some(err) = &state.runs_error {
        section = section.child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.danger.s700)
                .child(err.clone()),
        );
    }

    let selected_in_runs = state
        .selected_run_log_id
        .is_some_and(|sel_id| runs.iter().any(|r| r.id == sel_id));
    if let Some(sel_id) = state.selected_run_log_id
        && !selected_in_runs
    {
        section = section.child(render_run_log_panel(sel_id, None, state, theme, cx));
    }

    if runs.is_empty() {
        section = section.child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_5()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("조건에 맞는 정원사 실행 기록이 없어요."),
        );
    } else {
        let mut list = v_flex().w_full().min_w_0().gap_2();
        for run in runs {
            let run_id = run.id;
            let selected = state.selected_run_log_id == Some(run_id);
            let has_summary = !run.summary.trim().is_empty();
            let has_note = !run.note.trim().is_empty();
            let err_text = run
                .error
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let primary_summary = if has_summary {
                Some((run.summary.clone(), palette.text_main))
            } else {
                err_text.clone().map(|err| (err, palette.danger.s700))
            };
            let extra_error = if has_summary { err_text } else { None };
            let has_links = !run.tickets.is_empty() || !run.proposal_ids.is_empty();
            let run_repo = run.repo.clone();

            let row = h_flex()
                .w_full()
                .min_w_0()
                .justify_between()
                .items_start()
                .flex_wrap()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(if selected {
                    palette.primary
                } else {
                    palette.border
                })
                .bg(palette.surface)
                .px_3p5()
                .py_2p5()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            h_flex()
                                .items_center()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child(format!(
                                            "#{run_id} · {}",
                                            format_relative_time(&run.started_at)
                                        )),
                                )
                                .child(
                                    div()
                                        .id(gpui_kit::SharedString::from(format!(
                                            "gh-run-repo-{run_id}"
                                        )))
                                        .cursor_pointer()
                                        .text_size(text_badge_size())
                                        .font_semibold()
                                        .text_color(palette.primary)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_gardener_repo_filter(run_repo.clone(), cx);
                                        }))
                                        .child(run.repo.clone()),
                                )
                                .child(pill_badge(
                                    run.trigger.label(),
                                    PillTone::Neutral,
                                    palette,
                                    None,
                                ))
                                .child(pill_badge(
                                    run.status.label(),
                                    tone_to_pill(run.status.tone()),
                                    palette,
                                    None,
                                ))
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_muted)
                                        .child(format_duration_korean(run.duration_s)),
                                ),
                        )
                        .when_some(primary_summary, |col, (text, color)| {
                            col.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(text_badge_size())
                                    .text_color(color)
                                    .child(text),
                            )
                        })
                        .when(has_note, |col| {
                            col.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(run.note.clone()),
                            )
                        })
                        .when_some(extra_error, |col, err| {
                            col.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(text_badge_size())
                                    .text_color(palette.danger.s700)
                                    .child(err),
                            )
                        })
                        .when(has_links, |col| {
                            let mut links_row = h_flex().items_center().flex_wrap().gap_1p5();
                            for (idx, tk) in run.tickets.iter().enumerate() {
                                if let Some(url) = ticket_url_by_key.get(tk.as_str()).copied() {
                                    let url_owned = url.to_string();
                                    links_row = links_row.child(
                                        Button::new(gpui_kit::SharedString::from(format!(
                                            "gh-run-{run_id}-tk-{idx}"
                                        )))
                                        .small()
                                        .ghost()
                                        .icon(IconName::ExternalLink)
                                        .label(tk.clone())
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.open_url(&url_owned);
                                        })),
                                    );
                                } else {
                                    links_row = links_row.child(pill_badge(
                                        tk.clone(),
                                        PillTone::Neutral,
                                        palette,
                                        None,
                                    ));
                                }
                            }
                            for &pid in &run.proposal_ids {
                                let tip = proposal_by_id
                                    .get(&pid)
                                    .map(|p| p.title.clone())
                                    .unwrap_or_else(|| format!("제안 #{pid}"));
                                links_row = links_row.child(
                                    Button::new(gpui_kit::SharedString::from(format!(
                                        "gh-run-{run_id}-prop-{pid}"
                                    )))
                                    .small()
                                    .label(format!("제안 #{pid}"))
                                    .tooltip(tip)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.focus_gardener_proposal(pid, cx);
                                    })),
                                );
                            }
                            col.child(links_row)
                        }),
                )
                .child(
                    Button::new(gpui_kit::SharedString::from(format!("gh-log-{run_id}")))
                        .small()
                        .when(selected, |b| b.primary())
                        .label(if selected { "로그 닫기" } else { "로그" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.gardener_state.selected_run_log_id == Some(run_id) {
                                this.gardener_state.selected_run_log_id = None;
                                this.gardener_state.run_log = None;
                                cx.notify();
                            } else {
                                this.open_gardener_run_log(run_id, cx);
                            }
                        })),
                );

            if selected {
                list = list.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(row)
                        .child(render_run_log_panel(
                            run_id,
                            Some(run.status),
                            state,
                            theme,
                            cx,
                        )),
                );
            } else {
                list = list.child(row);
            }
        }
        section = section.child(list);

        if using_fetched_runs && state.runs.len() < state.runs_total {
            let loaded = state.runs.len();
            let total = state.runs_total;
            section = section.child(
                h_flex().justify_center().child(
                    Button::new("gh-runs-load-more")
                        .small()
                        .disabled(state.runs_loading || state.runs_loading_more)
                        .label(if state.runs_loading_more {
                            "불러오는 중…".to_string()
                        } else {
                            format!("더 보기 ({loaded}/{total})")
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fetch_more_gardener_runs(cx);
                        })),
                ),
            );
        }
    }

    section.into_any_element()
}

fn render_gardener_findings(
    shell: &DesktopShell,
    repo_names: &[String],
    effective_repo: &str,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let state = &shell.gardener_state;
    let data = state.findings_data.as_ref();
    let counts = data.map(|d| &d.counts);
    let findings = data.map(|d| d.findings.as_slice()).unwrap_or(&[]);
    let recurring: Vec<_> = if state.finding_status_filter == FindingFilter::Open {
        data.map(|d| {
            d.summary
                .iter()
                .filter(|s| s.pr_count >= 2)
                .take(8)
                .collect()
        })
        .unwrap_or_default()
    } else {
        Vec::new()
    };

    let status_bar = h_flex()
        .flex_wrap()
        .gap_2()
        .child(
            Button::new("gf-st-open")
                .small()
                .when(state.finding_status_filter == FindingFilter::Open, |b| {
                    b.primary()
                })
                .label(format!("열림 {}", counts.map(|c| c.open).unwrap_or(0)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.gardener_state.finding_status_filter = FindingFilter::Open;
                    this.fetch_gardener_findings_list(cx);
                })),
        )
        .child(
            Button::new("gf-st-encoded")
                .small()
                .when(state.finding_status_filter == FindingFilter::Encoded, |b| {
                    b.primary()
                })
                .label(format!("강제됨 {}", counts.map(|c| c.encoded).unwrap_or(0)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.gardener_state.finding_status_filter = FindingFilter::Encoded;
                    this.fetch_gardener_findings_list(cx);
                })),
        )
        .child(
            Button::new("gf-st-wontfix")
                .small()
                .when(state.finding_status_filter == FindingFilter::Wontfix, |b| {
                    b.primary()
                })
                .label(format!("무시 {}", counts.map(|c| c.wontfix).unwrap_or(0)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.gardener_state.finding_status_filter = FindingFilter::Wontfix;
                    this.fetch_gardener_findings_list(cx);
                })),
        )
        .child(
            Button::new("gf-st-all")
                .small()
                .when(state.finding_status_filter == FindingFilter::All, |b| {
                    b.primary()
                })
                .label(format!("전체 {}", counts.map(|c| c.total).unwrap_or(0)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.gardener_state.finding_status_filter = FindingFilter::All;
                    this.fetch_gardener_findings_list(cx);
                })),
        );

    let mut cat_bar = h_flex().flex_wrap().gap_2().child(
        Button::new("gf-cat-all")
            .small()
            .when(state.finding_category_filter.is_empty(), |b| b.primary())
            .label("전체 유형")
            .on_click(cx.listener(|this, _, _, cx| {
                this.gardener_state.finding_category_filter.clear();
                this.fetch_gardener_findings_list(cx);
            })),
    );
    for (key, label) in FINDING_CATEGORIES {
        let k = (*key).to_string();
        cat_bar = cat_bar.child(
            Button::new(gpui_kit::SharedString::from(format!("gf-cat-{key}")))
                .small()
                .when(state.finding_category_filter == *key, |b| b.primary())
                .label(*label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.gardener_state.finding_category_filter = k.clone();
                    this.fetch_gardener_findings_list(cx);
                })),
        );
    }

    let mut repo_bar = h_flex().flex_wrap().gap_2().child(
        Button::new("gf-repo-all")
            .small()
            .when(effective_repo.is_empty(), |b| b.primary())
            .label("전체 레포")
            .on_click(cx.listener(|this, _, _, cx| {
                this.set_gardener_repo_filter(String::new(), cx);
            })),
    );
    for (idx, r) in repo_names.iter().enumerate() {
        let repo = r.clone();
        repo_bar = repo_bar.child(
            Button::new(gpui_kit::SharedString::from(format!("gf-repo-{idx}")))
                .small()
                .when(effective_repo == r.as_str(), |b| b.primary())
                .label(r.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_gardener_repo_filter(repo.clone(), cx);
                })),
        );
    }

    let mut root = v_flex()
        .gap_3()
        .child(status_bar)
        .when(repo_names.len() > 1, |col| col.child(repo_bar))
        .child(cat_bar);

    if let Some(err) = &state.findings_error {
        root = root.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(err.clone()),
        );
    }

    if !recurring.is_empty() {
        let mut chips = h_flex().flex_wrap().gap_2();
        for item in recurring {
            chips = chips.child(pill_badge(
                format!(
                    "{} · {} (PR {}건)",
                    finding_category_label(&item.category),
                    format_gardener_target(&item.path, &item.symbol),
                    item.pr_count
                ),
                PillTone::Warning,
                palette,
                None,
            ));
        }
        root = root.child(
            v_flex()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_3()
                .child(
                    div()
                        .text_size(text_badge_size())
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("반복 지적 후보 (서로 다른 PR 2건 이상)"),
                )
                .child(chips),
        );
    }

    if state.findings_loading && data.is_none() {
        return root
            .child(
                div()
                    .p_6()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child("리뷰 지적 목록을 불러오는 중…"),
            )
            .into_any_element();
    }

    if findings.is_empty() {
        return root
            .child(
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_5()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child("조건에 맞는 리뷰 지적이 없어요."),
            )
            .into_any_element();
    }

    let mut list = v_flex().gap_2();
    for f in findings {
        let fid = f.id;
        let busy = state.busy_finding_id == Some(fid);
        let pr_url = f.pr_url.clone();
        let next_status = if f.status == ReviewFindingStatus::Open {
            ReviewFindingStatus::Wontfix
        } else {
            ReviewFindingStatus::Open
        };
        let btn_label = if f.status == ReviewFindingStatus::Open {
            "무시 (wontfix)"
        } else {
            "다시 open"
        };

        list = list.child(
            h_flex()
                .justify_between()
                .items_start()
                .flex_wrap()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_3p5()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(280.0))
                        .gap_1()
                        .child(
                            h_flex()
                                .items_center()
                                .flex_wrap()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .font_semibold()
                                        .text_color(palette.text_muted)
                                        .child(format!("#{fid}")),
                                )
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .font_semibold()
                                        .text_color(palette.primary)
                                        .child(f.repo.clone()),
                                )
                                .child(pill_badge(
                                    finding_category_label(&f.category),
                                    PillTone::Neutral,
                                    palette,
                                    None,
                                ))
                                .child(pill_badge(
                                    f.status.label(),
                                    tone_to_pill(f.status.tone()),
                                    palette,
                                    None,
                                ))
                                .when(!pr_url.is_empty(), |row| {
                                    let url = pr_url.clone();
                                    row.child(
                                        Button::new(gpui_kit::SharedString::from(format!(
                                            "gf-pr-{fid}"
                                        )))
                                        .small()
                                        .ghost()
                                        .icon(IconName::ExternalLink)
                                        .label(format_pr_label(&url))
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.open_url(&url);
                                        })),
                                    )
                                })
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_muted)
                                        .child(format_relative_time(&f.created_at)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(format_gardener_target(&f.path, &f.symbol)),
                        )
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_main)
                                .child(f.summary.clone()),
                        )
                        .when(!f.rule_candidate.trim().is_empty(), |col| {
                            col.child(
                                div()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(format!("규칙 후보: {}", f.rule_candidate)),
                            )
                        }),
                )
                .child(
                    Button::new(gpui_kit::SharedString::from(format!("gf-act-{fid}")))
                        .disabled(busy || state.busy_finding_id.is_some())
                        .label(btn_label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update_gardener_finding_status(fid, next_status, cx);
                        })),
                ),
        );
    }

    root.child(list).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tp_core::GardenerRepoStatus;

    #[test]
    fn has_running_checks_overview_runs_and_open_run_log() {
        let mut st = GardenerViewState::default();
        assert!(!st.has_running());

        // 1. overview running_run
        st.overview = Some(GardenerOverviewResponse {
            repos: vec![GardenerRepoStatus {
                repo: "acme/app".to_string(),
                running_run: Some(GardenerRun {
                    id: 1,
                    status: GardenerRunStatus::Running,
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert!(st.has_running());

        // 2. runs list contains Running
        st.overview = None;
        st.runs = vec![GardenerRun {
            id: 2,
            status: GardenerRunStatus::Running,
            ..Default::default()
        }];
        assert!(st.has_running());

        // 3. open run_log is Running
        st.runs.clear();
        st.run_log = Some(GardenerRunLogResponse {
            run: GardenerRun {
                id: 3,
                status: GardenerRunStatus::Running,
                ..Default::default()
            },
            ..Default::default()
        });
        assert!(st.has_running());

        // Completed run_log stops polling
        st.run_log.as_mut().unwrap().run.status = GardenerRunStatus::Noop;
        assert!(!st.has_running());
    }

    #[test]
    fn should_auto_fetch_overview_recovers_after_error_cooldown() {
        let now = Instant::now();
        let mut st = GardenerViewState::default();
        assert!(st.should_auto_fetch_overview(now));

        st.overview_loading = true;
        assert!(!st.should_auto_fetch_overview(now));

        st.overview_loading = false;
        st.overview_error = Some("network timeout".to_string());
        st.overview_retry_after = Some(now + Duration::from_secs(15));
        assert!(!st.should_auto_fetch_overview(now));
        assert!(st.should_auto_fetch_overview(now + Duration::from_secs(16)));

        st.overview = Some(GardenerOverviewResponse::default());
        assert!(!st.should_auto_fetch_overview(now + Duration::from_secs(30)));
    }

    #[test]
    fn unknown_repo_falls_back_to_empty_effective_repo() {
        let mut st = GardenerViewState {
            selected_repo: "acme/missing".to_string(),
            ..Default::default()
        };
        // Before overview loads, don't flag as unknown yet.
        assert!(!st.is_unknown_repo());
        assert_eq!(st.effective_repo(), "acme/missing");

        st.overview = Some(GardenerOverviewResponse {
            repos: vec![GardenerRepoStatus {
                repo: "acme/app".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert!(st.is_unknown_repo());
        assert_eq!(st.effective_repo(), "");

        st.selected_repo = "acme/app".to_string();
        assert!(!st.is_unknown_repo());
        assert_eq!(st.effective_repo(), "acme/app");
    }

    #[test]
    fn focus_proposal_expands_matches_filter_and_clears_conflicting_repo() {
        let mut st = GardenerViewState {
            tab: GardenerTab::Findings,
            selected_repo: "acme/other".to_string(),
            proposal_filter: ProposalFilter::Pending,
            overview: Some(GardenerOverviewResponse {
                repos: vec![
                    GardenerRepoStatus {
                        repo: "acme/app".to_string(),
                        ..Default::default()
                    },
                    GardenerRepoStatus {
                        repo: "acme/other".to_string(),
                        ..Default::default()
                    },
                ],
                proposals: vec![GardenerProposal {
                    id: 42,
                    repo: "acme/app".to_string(),
                    status: GardenerProposalStatus::Approved,
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };

        let repo_changed = st.focus_proposal(42);
        assert!(repo_changed);
        assert_eq!(st.tab, GardenerTab::Overview);
        assert_eq!(st.selected_repo, "");
        assert_eq!(st.proposal_filter, ProposalFilter::Approved);
        assert!(st.expanded_proposals.contains(&42));
        assert_eq!(st.focused_proposal_id, Some(42));
    }

    #[test]
    fn format_decided_meta_handles_defaults_and_empty() {
        assert_eq!(format_decided_meta(Some("alice"), None), None);
        assert_eq!(format_decided_meta(Some("alice"), Some("   ")), None);
        let formatted = format_decided_meta(None, Some("2026-01-01T00:00:00Z")).unwrap();
        assert!(formatted.starts_with("dashboard · "));
        let with_user = format_decided_meta(Some("kevin"), Some("2026-01-01T00:00:00Z")).unwrap();
        assert!(with_user.starts_with("kevin · "));
    }
}
