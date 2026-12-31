use crate::model_eval_view::render_model_eval_section;
use crate::shell::{DesktopShell, MonitoringSection};
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{
    PendingInputSync, PillTone, format_relative_time, pill_badge, text_badge_size,
    text_secondary_size,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    Disableable as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, hsla,
    prelude::FluentBuilder as _, px, rems,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use tp_core::{
    CONFIG_HISTORY_PAGE_SIZE, CORE_OVERVIEW_SPECS, ChatBtwMetrics, ChatCompactionRow,
    ChatResetMetrics, CiStats, CompactionPeriod,
    ConfigHistoryFilter, ConfigHistoryKind, ConfigHistoryRow, EventRow, HistoryDateRange,
    MetricPeriod, MetricSeriesSpec, MetricsDeltaTone, MetricsReport, MetricsToolFilter,
    MetricsUnit, MonitoringRole, REVIEW_RUN_SPEC, REVIEW_VERDICT_FILTERS, Review, ReviewVerdict,
    ServerProfile, SystemJob, SystemJobLog, SystemJobsResponse, TREND_METRIC_SPECS,
    TickAutomationsResponse, WAIT_TOTAL_SPEC, WORK_RUN_SPEC, automation_matches_role,
    available_config_history_actors, available_config_history_scopes, bucket_compactions,
    ci_measure_specs_for, compute_period_delta, config_actor_label, default_day_range,
    event_matches_role, filter_config_history,
    format_byte_size, format_config_value, format_int_commas, format_metric_value,
    format_signed_int_commas, format_timestamp_value, paginate_config_history,
    parse_history_date_ymd, pr_number_from_url, review_verdict_meta, short_utc_day,
    slice_metric_buckets, spread_summary_line, summarize_compactions, system_job_source_label,
    system_job_status_label, verdict_meta,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MetricsSubTab {
    #[default]
    Overview,
    Trend,
    Comparison,
    CiCd,
    ChatCompactions,
}

impl MetricsSubTab {
    pub const ALL: &'static [Self] = &[
        Self::Overview,
        Self::Trend,
        Self::Comparison,
        Self::CiCd,
        Self::ChatCompactions,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Overview => "개요",
            Self::Trend => "추이",
            Self::Comparison => "시점 비교",
            Self::CiCd => "CI / CD",
            Self::ChatCompactions => "채팅 압축",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MetricsTimeScope {
    #[default]
    Ticket,
    Run,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompactionsViewMode {
    #[default]
    Trends,
    Records,
}

#[derive(Debug, Clone, Default)]
pub struct MonitoringViewState {
    // Metrics
    pub metrics_tab: MetricsSubTab,
    pub metrics_tool: MetricsToolFilter,
    pub metrics_range: Option<tp_core::MetricsDayRange>,
    pub work_scope: MetricsTimeScope,
    pub review_scope: MetricsTimeScope,
    pub trend_metric_index: usize,
    pub metrics_report: Option<MetricsReport>,
    pub metrics_loading: bool,
    pub metrics_error: Option<String>,

    // Comparison
    pub selected_marker_id: Option<i64>,
    pub comparison_days: i64,
    pub comparison_report: Option<MetricsReport>,
    pub comparison_loading: bool,
    pub comparison_error: Option<String>,

    // Mark modal
    pub mark_modal_open: bool,
    pub mark_busy: bool,
    pub mark_error: Option<String>,
    pub mark_input_sync: PendingInputSync,

    // Method dialog/panel
    pub method_modal_open: bool,

    // CI/CD
    pub selected_ci_key: String,

    // Chat Compactions
    pub compaction_period: CompactionPeriod,
    pub compaction_view: CompactionsViewMode,
    pub compactions: Vec<ChatCompactionRow>,
    pub compactions_resets: Option<ChatResetMetrics>,
    pub compactions_btw: Option<ChatBtwMetrics>,
    pub compactions_loaded: bool,
    pub compactions_loading: bool,
    pub compactions_error: Option<String>,
    pub selected_compaction_id: Option<i64>,

    // Reviews
    pub reviews: Vec<Review>,
    pub reviews_loaded: bool,
    pub reviews_loading: bool,
    pub reviews_error: Option<String>,
    pub review_verdict_filter: Option<ReviewVerdict>,
    pub expanded_review_ids: HashSet<i64>,

    // Log (events + tick automations)
    pub events: Vec<EventRow>,
    pub events_loaded: bool,
    pub events_loading: bool,
    pub events_error: Option<String>,
    pub event_kind_filter: String,
    pub event_search: String,
    pub tick_automations: Option<TickAutomationsResponse>,
    pub tick_automations_loading: bool,
    pub tick_automations_error: Option<String>,

    // System Jobs
    pub system_jobs: Option<SystemJobsResponse>,
    pub system_jobs_loading: bool,
    pub system_jobs_error: Option<String>,
    pub system_jobs_source: String,
    pub system_jobs_show_apps: bool,
    pub selected_job_id: Option<String>,
    pub selected_job_log_index: usize,
    pub selected_job_log: Option<SystemJobLog>,
    pub selected_job_log_loading: bool,
    pub selected_job_log_error: Option<String>,

    // Settings History
    pub history_rows: Vec<ConfigHistoryRow>,
    pub history_loaded: bool,
    pub history_loading: bool,
    pub history_error: Option<String>,
    pub history_kind: ConfigHistoryKind,
    pub history_scope: String,
    pub history_scope_search: String,
    pub history_actor: String,
    pub history_date_range: HistoryDateRange,
    pub history_date_from: String,
    pub history_date_to: String,
    pub history_page: usize,
}

impl MonitoringViewState {
    pub fn new() -> Self {
        Self {
            comparison_days: 14,
            selected_ci_key: "ci_per_ticket".to_string(),
            ..Self::default()
        }
    }

    pub fn reset_for_profile_switch(&mut self) {
        let tab = self.metrics_tab;
        *self = Self::new();
        self.metrics_tab = tab;
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_monitoring_view(
    shell: &DesktopShell,
    _profile: Option<&ServerProfile>,
    section: MonitoringSection,
    log_search_input: &Entity<InputState>,
    mark_label_input: &Entity<InputState>,
    history_scope_search_input: &Entity<InputState>,
    history_date_from_input: &Entity<InputState>,
    history_date_to_input: &Entity<InputState>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;

    let body: AnyElement = match section {
        MonitoringSection::Hub => render_monitoring_hub(&palette, cx),
        MonitoringSection::Metrics => render_metrics_section(shell, &palette, mark_label_input, cx),
        MonitoringSection::ModelEval => render_model_eval_section(shell, &palette, cx),
        MonitoringSection::Dispatch => render_log_section(
            shell,
            &palette,
            log_search_input,
            Some(MonitoringRole::Dispatch),
            cx,
        ),
        MonitoringSection::Reviews => render_reviews_section(shell, &palette, cx),
        MonitoringSection::Deploy => render_log_section(
            shell,
            &palette,
            log_search_input,
            Some(MonitoringRole::Deploy),
            cx,
        ),
        MonitoringSection::Cleanup => render_log_section(
            shell,
            &palette,
            log_search_input,
            Some(MonitoringRole::Cleanup),
            cx,
        ),
        MonitoringSection::Log => render_log_section(shell, &palette, log_search_input, None, cx),
        MonitoringSection::SystemJobs => render_system_jobs_section(shell, &palette, cx),
        MonitoringSection::SettingsHistory => render_history_section(
            shell,
            &palette,
            history_scope_search_input,
            history_date_from_input,
            history_date_to_input,
            cx,
        ),
    };

    let nav_tabs = [
        (MonitoringSection::Hub, "모니터링 홈"),
        (MonitoringSection::Metrics, "지표"),
        (MonitoringSection::ModelEval, "모델 평가"),
        (MonitoringSection::Dispatch, "배차 담당"),
        (MonitoringSection::Reviews, "리뷰어"),
        (MonitoringSection::Deploy, "배포 담당"),
        (MonitoringSection::Cleanup, "청소부"),
        (MonitoringSection::Log, "전체 로그"),
        (MonitoringSection::SystemJobs, "시스템 자동화"),
        (MonitoringSection::SettingsHistory, "설정 이력"),
    ];

    let mut top_nav = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_2()
        .pb_3()
        .border_b_1()
        .border_color(palette.border);
    for (sec, label) in nav_tabs {
        let active = sec == section;
        top_nav = top_nav.child(
            Button::new(("mon-nav", sec as usize))
                .label(label)
                .map(|b| if active { b.primary() } else { b.ghost() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_monitoring(sec, cx);
                })),
        );
    }

    v_flex()
        .id("monitoring-view-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scrollbar()
        .p_5()
        .gap_4()
        .child(top_nav)
        .child(body)
        .into_any_element()
}

fn help_tip_icon(id: impl Into<String>, tip: &'static str, palette: &TpPalette) -> AnyElement {
    let tip_text = SharedString::from(tip);
    div()
        .id(SharedString::from(id.into()))
        .size(px(16.0))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(palette.grey.s100)
        .text_size(rems(0.6875))
        .font_semibold()
        .text_color(palette.text_muted)
        .cursor_pointer()
        .hover(|s| s.bg(palette.grey.s200).text_color(palette.text_main))
        .tooltip(move |window, cx| Tooltip::new(tip_text.clone()).build(window, cx))
        .child("?")
        .into_any_element()
}

fn low_sample_badge(id: impl Into<String>, n: i64, palette: &TpPalette) -> AnyElement {
    let tip = SharedString::from(format!("표본 부족 (n={n}, 10개 미만)"));
    div()
        .id(SharedString::from(id.into()))
        .flex_shrink_0()
        .rounded_full()
        .bg(palette.grey.s100)
        .px_1p5()
        .py(px(1.0))
        .text_size(rems(0.625))
        .font_semibold()
        .text_color(palette.text_muted)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child("n<10")
        .into_any_element()
}

// ------------------------------------------------------------ Hub

fn render_monitoring_hub(palette: &TpPalette, cx: &mut Context<DesktopShell>) -> AnyElement {
    let items: &[(MonitoringSection, IconName, &str, &[&str])] = &[
        (
            MonitoringSection::Metrics,
            IconName::LayoutDashboard,
            "지표",
            &["도달률", "토큰", "작업 시간", "CI/CD"],
        ),
        (
            MonitoringSection::ModelEval,
            IconName::Bot,
            "모델 평가",
            &["실운영 비교", "벤치마크", "케이스"],
        ),
        (
            MonitoringSection::Dispatch,
            IconName::Info,
            "배차 담당",
            &["배정", "재작업", "시간 초과"],
        ),
        (
            MonitoringSection::Reviews,
            IconName::CircleCheck,
            "리뷰어",
            &["AI 리뷰", "판정 배지", "PR"],
        ),
        (
            MonitoringSection::Deploy,
            IconName::ArrowUp,
            "배포 담당",
            &["승인", "머지", "릴리스"],
        ),
        (
            MonitoringSection::Cleanup,
            IconName::Info,
            "청소부",
            &["워크트리", "브랜치 정리"],
        ),
        (
            MonitoringSection::Log,
            IconName::Info,
            "전체 로그",
            &["이벤트 검색", "tp tick"],
        ),
        (
            MonitoringSection::SystemJobs,
            IconName::Settings2,
            "시스템 자동화",
            &["launchd", "cron", "실행 로그"],
        ),
        (
            MonitoringSection::SettingsHistory,
            IconName::Settings,
            "설정 이력",
            &["변경 내역", "diff 비교"],
        ),
    ];

    let mut grid = h_flex().w_full().flex_wrap().gap_3();
    for (sec, icon, title, tags) in items {
        let target = *sec;
        let mut badge_row = h_flex().w_full().flex_wrap().gap_1();
        for tag in *tags {
            badge_row = badge_row.child(pill_badge(*tag, PillTone::Neutral, palette, None));
        }
        grid = grid.child(
            div()
                .id(("mon-hub-card", target as usize))
                .w(rems(20.0))
                .flex_grow(1.0)
                .cursor_pointer()
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .hover(|s| s.bg(palette.grey.s50))
                .p_4()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_monitoring(target, cx);
                }))
                .child(
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            Icon::new(icon.clone())
                                                .small()
                                                .text_color(palette.primary),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_bold()
                                                .text_color(palette.text_main)
                                                .child(*title),
                                        ),
                                )
                                .child(
                                    Icon::new(IconName::ChevronRight)
                                        .small()
                                        .text_color(palette.text_muted),
                                ),
                        )
                        .child(badge_row),
                ),
        );
    }

    v_flex()
        .w_full()
        .gap_4()
        .child(
            div()
                .text_xl()
                .font_bold()
                .text_color(palette.text_main)
                .child("모니터링"),
        )
        .child(grid)
        .into_any_element()
}

// ------------------------------------------------------------ Metrics

fn delta_tone_to_pill(tone: MetricsDeltaTone) -> PillTone {
    match tone {
        MetricsDeltaTone::Success => PillTone::Success,
        MetricsDeltaTone::Danger => PillTone::Danger,
        MetricsDeltaTone::Neutral => PillTone::Neutral,
    }
}

fn render_metrics_section(
    shell: &DesktopShell,
    palette: &TpPalette,
    mark_label_input: &Entity<InputState>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;
    let tab = st.metrics_tab;

    let header = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_xl()
                .font_bold()
                .text_color(palette.text_main)
                .child("지표"),
        )
        .when(tab != MetricsSubTab::ChatCompactions, |row| {
            row.child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("metrics-method-toggle")
                            .label("계산 방법")
                            .map(|b| if st.method_modal_open { b.primary() } else { b.outline() })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.monitoring_state.method_modal_open =
                                    !this.monitoring_state.method_modal_open;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("metrics-refresh")
                            .icon(IconName::RefreshCw)
                            .label("새로고침")
                            .ghost()
                            .disabled(st.metrics_loading || st.comparison_loading)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fetch_metrics_data(cx);
                                if let Some(mid) = this.monitoring_state.selected_marker_id {
                                    let days = this.monitoring_state.comparison_days.clamp(1, 90);
                                    this.fetch_metrics_comparison(mid, days, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("metrics-mark-open")
                            .icon(IconName::Plus)
                            .label("시점 기록")
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.monitoring_state.mark_modal_open = true;
                                this.monitoring_state.mark_error = None;
                                cx.notify();
                            })),
                    ),
            )
        });

    let mut sub_tabs = h_flex().w_full().flex_wrap().gap_2();
    for t in MetricsSubTab::ALL {
        let active = *t == tab;
        let next = *t;
        sub_tabs = sub_tabs.child(
            Button::new(("metrics-tab", next as usize))
                .label(next.label())
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.monitoring_state.metrics_tab = next;
                    if next == MetricsSubTab::ChatCompactions
                        && !this.monitoring_state.compactions_loaded
                    {
                        this.fetch_chat_compactions_data(cx);
                    } else if next != MetricsSubTab::ChatCompactions
                        && this.monitoring_state.metrics_report.is_none()
                        && !this.monitoring_state.metrics_loading
                    {
                        this.fetch_metrics_data(cx);
                    }
                    cx.notify();
                })),
        );
    }

    let content: AnyElement = if tab == MetricsSubTab::ChatCompactions {
        render_chat_compactions_tab(shell, palette, cx)
    } else {
        render_pipeline_metrics_tab(shell, palette, cx)
    };

    let mut root = v_flex()
        .w_full()
        .gap_3()
        .child(header)
        .child(sub_tabs)
        .when(st.method_modal_open, |col| {
            col.child(render_metrics_method_panel(palette, cx))
        })
        .child(content);

    if st.mark_modal_open {
        root = root.child(render_mark_modal(shell, palette, mark_label_input, cx));
    }

    root.into_any_element()
}

/// Concise KPI definitions shown on card `?` hover tooltips.
fn overview_kpi_help(idx: usize) -> &'static str {
    match idx {
        0 => "첫 프로덕션 확인 전 BLOCKED·답장·override·수동 수정 요청이 없던 티켓 비율입니다.",
        1 => "작업·수정·충돌 해결·리뷰 세션의 신규 토큰(입력+캐시 쓰기+출력) 합계 평균입니다. 캐시 읽기는 별도 집계합니다.",
        2 => "대기 시간을 뺀 작업·수정·충돌 해결 에이전트 실행 시간입니다(티켓당 합계 / 실행 1회).",
        3 => "PR별 AI 리뷰 실행 시간입니다. 여러 PR을 본 리뷰는 시작~종료 구간으로 배분합니다.",
        _ => "에이전트 실행을 뺀 파이프라인 전이 대기시간 합계입니다.",
    }
}

/// Concise metrics calculation reference (details open via "계산 방법" button).
const METRICS_METHOD_PARAGRAPHS: &[(&str, &str)] = &[
    ("집계 단위", "UTC 일 단위 · 최근 30일(7일·14일·30일 차트)"),
    (
        "무개입 도달률",
        "첫 프로덕션 확인(prs.prod_at) 전 BLOCKED·답장·override·수동 수정 요청이 없던 티켓 비율",
    ),
    (
        "티켓당 토큰",
        "입력+캐시 쓰기+출력 합계 평균(캐시 읽기 별도 집계, 하위 에이전트 포함)",
    ),
    (
        "실행 · 검증 토큰",
        "작업 세션 합 ÷ 리뷰 세션 합. 일부 단계가 누락된 티켓은 제외하고 부분 집계로 표시",
    ),
    (
        "실질 작업 · 리뷰 시간",
        "대기 시간을 뺀 에이전트 실행 시간(평균·p50·p75·p99)",
    ),
    (
        "리뷰 · 수정 · 소요 시간",
        "첫 AI 리뷰 승인율, PR당 수정 라운드, 머지·배포 중앙 소요 시간",
    ),
    (
        "도구 호출 · 반복 패턴",
        "실행 종료 기준 호출 수, 중복 오류 병합, 충돌 수정 실행 집계",
    ),
    (
        "하위 에이전트",
        "Agent·Task / spawn_agent / invoke_subagent 요청 수 및 토큰 사용률",
    ),
    (
        "비프롬프트 시스템 대기",
        "①큐→착수 ②완료→리뷰 ③수정→재작업 ④승인→머지 ⑤배포→반영 5개 구간 합계",
    ),
    (
        "CI / CD 시간",
        "GitHub Actions 실행·대기열 시간(run_attempt=1, 취소·건너뜀 제외)",
    ),
    (
        "ws-set 누락",
        "직접 추적 실행 + 과거 종료·시간 초과 이벤트 누락 합산",
    ),
    (
        "도구별 기준",
        "티켓·PR 지표는 첫 작업 실행 도구, 실행 지표는 각 실행 도구 기준",
    ),
];

fn render_metrics_method_panel(
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut body = v_flex().w_full().gap_2p5();
    for (title, text) in METRICS_METHOD_PARAGRAPHS {
        body = body.child(
            v_flex()
                .w_full()
                .gap_0p5()
                .child(
                    div()
                        .text_size(text_badge_size())
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child(*title),
                )
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .line_height(rems(1.35))
                        .text_color(palette.text_muted)
                        .child(*text),
                ),
        );
    }

    div()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .child(
            v_flex()
                .w_full()
                .gap_3()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("지표 계산 방법"),
                        )
                        .child(
                            Button::new("metrics-method-close")
                                .icon(IconName::Close)
                                .small()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.monitoring_state.method_modal_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .child(body),
        )
        .into_any_element()
}

fn render_pipeline_metrics_tab(
    shell: &DesktopShell,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;
    let tab = st.metrics_tab;
    let active_range = st.metrics_range.unwrap_or_else(|| {
        st.metrics_report
            .as_ref()
            .map(|r| default_day_range(r.all_buckets()))
            .unwrap_or(tp_core::MetricsDayRange::Days30)
    });

    let mut filter_bar = h_flex().w_full().flex_wrap().items_center().gap_3();
    let mut tool_group = h_flex().flex_wrap().gap_1p5();
    for tool in MetricsToolFilter::ALL {
        let active = *tool == st.metrics_tool;
        let next = *tool;
        tool_group = tool_group.child(
            Button::new(("metrics-tool", next as usize))
                .label(next.label())
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.monitoring_state.metrics_tool = next;
                    cx.notify();
                })),
        );
    }
    filter_bar = filter_bar.child(tool_group);

    if tab != MetricsSubTab::Comparison {
        let mut range_group = h_flex().flex_wrap().gap_1p5();
        for range in tp_core::MetricsDayRange::ALL {
            let active = *range == active_range;
            let next = *range;
            range_group = range_group.child(
                Button::new(("metrics-range", next as usize))
                    .label(next.label())
                    .small()
                    .map(|b| if active { b.primary() } else { b.outline() })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.monitoring_state.metrics_range = Some(next);
                        cx.notify();
                    })),
            );
        }
        filter_bar = filter_bar.child(range_group);
    }

    let mut col = v_flex().w_full().gap_3().child(filter_bar);

    if let Some(err) = &st.metrics_error {
        col = col.child(status_banner(
            format!("지표를 불러오지 못했어요: {err}"),
            true,
            palette,
        ));
    }

    let Some(report) = st.metrics_report.as_ref() else {
        if st.metrics_error.is_none() {
            col = col.child(status_banner("지표를 불러오는 중…", false, palette));
        }
        return col.into_any_element();
    };

    let buckets = slice_metric_buckets(report, active_range);
    let period_info = if tab == MetricsSubTab::Comparison {
        "시점 전후 비교 · UTC".to_string()
    } else {
        let start = report.period.start.get(..10).unwrap_or(&report.period.start);
        let end = report.period.end.get(..10).unwrap_or(&report.period.end);
        format!(
            "최근 {}일 차트 · 요약 30일 · {start} ~ {end} UTC",
            active_range.days()
        )
    };
    col = col.child(
        div()
            .text_size(text_badge_size())
            .text_color(palette.text_muted)
            .child(period_info),
    );

    if !report.initialized || report.pending > 0 {
        let msg = if report.initialized {
            format!("실행 중 또는 집계 대기 {}개", format_int_commas(report.pending))
        } else {
            "첫 tick에서 이전 실행의 사용량 집계를 시작해요.".to_string()
        };
        col = col.child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(msg),
        );
    }

    match tab {
        MetricsSubTab::Overview => {
            col = col.child(render_metrics_overview(shell, report, buckets, palette, cx));
        }
        MetricsSubTab::Trend => {
            col = col.child(render_metrics_trend(shell, report, buckets, palette, cx));
        }
        MetricsSubTab::Comparison => {
            col = col.child(render_metrics_comparison(shell, report, palette, cx));
        }
        MetricsSubTab::CiCd => {
            col = col.child(render_metrics_cicd(shell, report, buckets, palette, cx));
        }
        MetricsSubTab::ChatCompactions => {}
    }

    col.into_any_element()
}

fn render_metrics_overview(
    shell: &DesktopShell,
    report: &MetricsReport,
    buckets: &[MetricPeriod],
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;
    let tool = st.metrics_tool;

    let mut grid = h_flex().w_full().flex_wrap().gap_3();
    for (idx, base_spec) in CORE_OVERVIEW_SPECS.iter().enumerate() {
        let (spec, scope_toggle) = match idx {
            2 => {
                let s = if st.work_scope == MetricsTimeScope::Run {
                    WORK_RUN_SPEC
                } else {
                    *base_spec
                };
                (s, Some((2usize, st.work_scope)))
            }
            3 => {
                let s = if st.review_scope == MetricsTimeScope::Run {
                    REVIEW_RUN_SPEC
                } else {
                    *base_spec
                };
                (s, Some((3usize, st.review_scope)))
            }
            _ => (*base_spec, None),
        };

        let series_list = spec.series_for(tool);
        let is_multi = series_list.len() > 1;
        let single_delta = if !is_multi {
            series_list
                .first()
                .and_then(|s| compute_period_delta(report.all_buckets(), &s.key, spec.unit, spec.better))
        } else {
            None
        };

        let mut header_row = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_wrap()
                    .child(
                        div()
                            .text_sm()
                            .font_bold()
                            .text_color(palette.text_main)
                            .child(spec.label),
                    )
                    .child(help_tip_icon(
                        format!("metrics-kpi-help-{idx}"),
                        overview_kpi_help(idx),
                        palette,
                    ))
                    .when_some(single_delta, |row, d| {
                        row.child(pill_badge(d.text, delta_tone_to_pill(d.tone), palette, None))
                    }),
            );

        if let Some((card_idx, cur_scope)) = scope_toggle {
            header_row = header_row.child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new(("scope-ticket", card_idx))
                            .label("티켓당")
                            .small()
                            .map(|b| {
                                if cur_scope == MetricsTimeScope::Ticket {
                                    b.primary()
                                } else {
                                    b.outline()
                                }
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if card_idx == 2 {
                                    this.monitoring_state.work_scope = MetricsTimeScope::Ticket;
                                } else {
                                    this.monitoring_state.review_scope = MetricsTimeScope::Ticket;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("scope-run", card_idx))
                            .label("실행 1회당")
                            .small()
                            .map(|b| {
                                if cur_scope == MetricsTimeScope::Run {
                                    b.primary()
                                } else {
                                    b.outline()
                                }
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if card_idx == 2 {
                                    this.monitoring_state.work_scope = MetricsTimeScope::Run;
                                } else {
                                    this.monitoring_state.review_scope = MetricsTimeScope::Run;
                                }
                                cx.notify();
                            })),
                    ),
            );
        }

        let value_block: AnyElement = if is_multi {
            let mut row = h_flex().gap_4().flex_wrap();
            for s in &series_list {
                let tv = report.period.value_of(&s.key);
                let tn = report.period.sample_of(&s.key);
                let td = compute_period_delta(report.all_buckets(), &s.key, spec.unit, spec.better);
                let color = tool_series_color(s.tool_suffix, palette);
                let mut col = v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(div().size(px(7.0)).rounded_full().bg(color))
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .font_semibold()
                                    .text_color(palette.text_muted)
                                    .child(s.label),
                            )
                            .when_some(td, |r, d| {
                                r.child(pill_badge(
                                    d.text,
                                    delta_tone_to_pill(d.tone),
                                    palette,
                                    None,
                                ))
                            }),
                    )
                    .child(
                        h_flex()
                            .items_baseline()
                            .gap_1()
                            .child(
                                div()
                                    .text_lg()
                                    .font_bold()
                                    .text_color(palette.text_main)
                                    .child(format_metric_value(tv, spec.unit, false)),
                            )
                            .when(spec.unit == MetricsUnit::Tokens && tv.is_some(), |r| {
                                r.child(
                                    div()
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_muted)
                                        .child("토큰"),
                                )
                            }),
                    );
                if let Some(sp) = spec.spread {
                    col = col.child(
                        div()
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .child(spread_summary_line(
                                &report.period,
                                sp,
                                s.tool_suffix,
                                spec.unit,
                            )),
                    );
                }
                col = col.child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(format!("{} {}개", spec.sample_label, format_int_commas(tn))),
                );
                row = row.child(col);
            }
            row.into_any_element()
        } else {
            let s = &series_list[0];
            let val = report.period.value_of(&s.key);
            let sample_n = report.period.sample_of(&s.key);
            let mut vb = v_flex().gap_1().child(
                h_flex()
                    .items_baseline()
                    .gap_1()
                    .child(
                        div()
                            .text_2xl()
                            .font_bold()
                            .text_color(palette.text_main)
                            .child(format_metric_value(val, spec.unit, false)),
                    )
                    .when(spec.unit == MetricsUnit::Tokens && val.is_some(), |r| {
                        r.child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child("토큰"),
                        )
                    }),
            );
            if let Some(sp) = spec.spread {
                vb = vb.child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(spread_summary_line(
                            &report.period,
                            sp,
                            s.tool_suffix,
                            spec.unit,
                        )),
                );
            }
            vb = vb.child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child(format!("{} {}개", spec.sample_label, format_int_commas(sample_n))),
            );
            vb.into_any_element()
        };

        let chart_el = if is_multi {
            let ticks: Vec<String> = buckets.iter().map(|b| short_utc_day(&b.start)).collect();
            let chart_series: Vec<(&str, Hsla, Vec<Option<f64>>)> = series_list
                .iter()
                .map(|s| {
                    let vals = buckets.iter().map(|b| b.value_of(&s.key)).collect();
                    (s.label, tool_series_color(s.tool_suffix, palette), vals)
                })
                .collect();
            render_grouped_bar_chart(&ticks, &chart_series, spec.unit, 92.0, palette)
        } else {
            let key = &series_list[0].key;
            let points: Vec<(String, Option<f64>)> = buckets
                .iter()
                .map(|b| (short_utc_day(&b.start), b.value_of(key)))
                .collect();
            render_bar_chart(&points, spec.unit, palette.primary, 92.0, palette)
        };

        grid = grid.child(
            v_flex()
                .w(rems(26.0))
                .flex_grow(1.0)
                .min_w_0()
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_4()
                .gap_3()
                .child(header_row)
                .child(value_block)
                .child(chart_el),
        );
    }

    // System Wait Summary Card
    let wait_series = WAIT_TOTAL_SPEC.series_for(tool);
    let wait_multi = wait_series.len() > 1;
    let wait_card = if wait_multi {
        let mut tool_row = h_flex().gap_6().flex_wrap();
        for s in &wait_series {
            let wv = report.period.value_of(&s.key);
            let wn = report.period.sample_of(&s.key);
            let wd = compute_period_delta(
                report.all_buckets(),
                &s.key,
                WAIT_TOTAL_SPEC.unit,
                WAIT_TOTAL_SPEC.better,
            );
            let color = tool_series_color(s.tool_suffix, palette);
            tool_row = tool_row.child(
                v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(div().size(px(7.0)).rounded_full().bg(color))
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .font_semibold()
                                    .text_color(palette.text_muted)
                                    .child(s.label),
                            )
                            .when_some(wd, |r, d| {
                                r.child(pill_badge(
                                    d.text,
                                    delta_tone_to_pill(d.tone),
                                    palette,
                                    None,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .text_lg()
                            .font_bold()
                            .text_color(palette.text_main)
                            .child(format_metric_value(wv, WAIT_TOTAL_SPEC.unit, false)),
                    )
                    .child(
                        div()
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .child(spread_summary_line(
                                &report.period,
                                "wait_total",
                                s.tool_suffix,
                                WAIT_TOTAL_SPEC.unit,
                            )),
                    )
                    .child(
                        div()
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .child(format!("티켓 {}개", format_int_commas(wn))),
                    ),
            );
        }
        let ticks: Vec<String> = buckets.iter().map(|b| short_utc_day(&b.start)).collect();
        let chart_series: Vec<(&str, Hsla, Vec<Option<f64>>)> = wait_series
            .iter()
            .map(|s| {
                let vals = buckets.iter().map(|b| b.value_of(&s.key)).collect();
                (s.label, tool_series_color(s.tool_suffix, palette), vals)
            })
            .collect();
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
                    .gap_1p5()
                    .child(
                        div()
                            .text_sm()
                            .font_bold()
                            .text_color(palette.text_main)
                            .child("비프롬프트 시스템 대기시간 · 평균"),
                    )
                    .child(help_tip_icon(
                        "metrics-wait-help-multi",
                        overview_kpi_help(4),
                        palette,
                    )),
            )
            .child(tool_row)
            .child(render_grouped_bar_chart(
                &ticks,
                &chart_series,
                WAIT_TOTAL_SPEC.unit,
                84.0,
                palette,
            ))
    } else {
        let ws = &wait_series[0];
        let wait_val = report.period.value_of(&ws.key);
        let wait_delta = compute_period_delta(
            report.all_buckets(),
            &ws.key,
            WAIT_TOTAL_SPEC.unit,
            WAIT_TOTAL_SPEC.better,
        );
        let wait_points: Vec<(String, Option<f64>)> = buckets
            .iter()
            .map(|b| (short_utc_day(&b.start), b.value_of(&ws.key)))
            .collect();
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
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_bold()
                                    .text_color(palette.text_main)
                                    .child("비프롬프트 시스템 대기시간 · 평균"),
                            )
                            .child(help_tip_icon(
                                "metrics-wait-help-single",
                                overview_kpi_help(4),
                                palette,
                            ))
                            .when_some(wait_delta, |r, d| {
                                r.child(pill_badge(
                                    d.text,
                                    delta_tone_to_pill(d.tone),
                                    palette,
                                    None,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .text_lg()
                            .font_bold()
                            .text_color(palette.text_main)
                            .child(format_metric_value(wait_val, WAIT_TOTAL_SPEC.unit, false)),
                    ),
            )
            .child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child(spread_summary_line(
                        &report.period,
                        "wait_total",
                        ws.tool_suffix,
                        WAIT_TOTAL_SPEC.unit,
                    )),
            )
            .child(render_bar_chart(
                &wait_points,
                WAIT_TOTAL_SPEC.unit,
                palette.info.s500,
                84.0,
                palette,
            ))
    };

    v_flex()
        .w_full()
        .gap_3()
        .child(grid)
        .child(wait_card)
        .into_any_element()
}

fn render_metrics_trend(
    shell: &DesktopShell,
    report: &MetricsReport,
    buckets: &[MetricPeriod],
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;
    let idx = st
        .trend_metric_index
        .min(TREND_METRIC_SPECS.len().saturating_sub(1));
    let spec: MetricSeriesSpec = TREND_METRIC_SPECS[idx];
    let series_list = spec.series_for(st.metrics_tool);
    let is_multi = series_list.len() > 1;

    let mut selector = h_flex().w_full().flex_wrap().gap_1p5();
    for (i, item) in TREND_METRIC_SPECS.iter().enumerate() {
        let active = i == idx;
        selector = selector.child(
            Button::new(("trend-metric", i))
                .label(item.label)
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.monitoring_state.trend_metric_index = i;
                    cx.notify();
                })),
        );
    }

    let chart_el = if is_multi {
        let ticks: Vec<String> = buckets.iter().map(|b| short_utc_day(&b.start)).collect();
        let chart_series: Vec<(&str, Hsla, Vec<Option<f64>>)> = series_list
            .iter()
            .map(|s| {
                let vals = buckets.iter().map(|b| b.value_of(&s.key)).collect();
                (s.label, tool_series_color(s.tool_suffix, palette), vals)
            })
            .collect();
        render_grouped_bar_chart(&ticks, &chart_series, spec.unit, 160.0, palette)
    } else {
        let key = &series_list[0].key;
        let points: Vec<(String, Option<f64>)> = buckets
            .iter()
            .map(|b| (short_utc_day(&b.start), b.value_of(key)))
            .collect();
        render_bar_chart(&points, spec.unit, palette.primary, 160.0, palette)
    };

    let mut table = v_flex().w_full().gap_1();
    if is_multi {
        let mut head = h_flex()
            .w_full()
            .justify_between()
            .py_1()
            .border_b_1()
            .border_color(palette.border)
            .text_size(text_badge_size())
            .font_semibold()
            .text_color(palette.text_muted)
            .child(div().flex_1().child("날짜"));
        for s in &series_list {
            head = head.child(div().w(rems(8.5)).text_right().child(s.label));
        }
        table = table.child(head);
        for b in buckets.iter().rev().take(14) {
            let mut row = h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .py_1()
                .border_b_1()
                .border_color(palette.border)
                .text_size(text_secondary_size())
                .child(
                    div()
                        .flex_1()
                        .text_color(palette.text_muted)
                        .child(b.start.get(..10).unwrap_or(&b.start).to_string()),
                );
            for s in &series_list {
                let v = b.value_of(&s.key);
                let n = b.sample_of(&s.key);
                row = row.child(
                    h_flex()
                        .w(rems(8.5))
                        .justify_end()
                        .gap_1p5()
                        .child(
                            div()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(format_metric_value(v, spec.unit, spec.unit == MetricsUnit::Tokens)),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(format!("({})", format_int_commas(n))),
                        ),
                );
            }
            table = table.child(row);
        }
    } else {
        let key = &series_list[0].key;
        for b in buckets.iter().rev().take(14) {
            let v = b.value_of(key);
            let n = b.sample_of(key);
            table = table.child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .py_1()
                    .border_b_1()
                    .border_color(palette.border)
                    .text_size(text_secondary_size())
                    .child(
                        div()
                            .text_color(palette.text_muted)
                            .child(b.start.get(..10).unwrap_or(&b.start).to_string()),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                div()
                                    .font_semibold()
                                    .text_color(palette.text_main)
                                    .child(format_metric_value(v, spec.unit, false)),
                            )
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(format!("n={}", format_int_commas(n))),
                            ),
                    ),
            );
        }
    }

    let summary_el: AnyElement = if is_multi {
        let mut row = h_flex().gap_3().flex_wrap().items_center();
        for s in &series_list {
            row = row.child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .size(px(7.0))
                            .rounded_full()
                            .bg(tool_series_color(s.tool_suffix, palette)),
                    )
                    .child(
                        div()
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .child(s.label),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(palette.text_main)
                            .child(format_metric_value(
                                report.period.value_of(&s.key),
                                spec.unit,
                                false,
                            )),
                    ),
            );
        }
        row.into_any_element()
    } else {
        let key = &series_list[0].key;
        div()
            .text_sm()
            .font_semibold()
            .text_color(palette.primary)
            .child(format!(
                "기간 요약: {}",
                format_metric_value(report.period.value_of(key), spec.unit, false)
            ))
            .into_any_element()
    };

    v_flex()
        .w_full()
        .gap_3()
        .child(selector)
        .child(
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
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_base()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child(if spec.total_only && st.metrics_tool != MetricsToolFilter::All {
                                    format!("{} (전체만)", spec.label)
                                } else {
                                    spec.label.to_string()
                                }),
                        )
                        .child(summary_el),
                )
                .child(chart_el)
                .child(
                    div()
                        .pt_2()
                        .text_size(text_badge_size())
                        .font_semibold()
                        .text_color(palette.text_muted)
                        .child("최근 일별 값 (최대 14일)"),
                )
                .child(table),
        )
        .into_any_element()
}

fn render_metrics_comparison(
    shell: &DesktopShell,
    report: &MetricsReport,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;

    let mut marker_chips = h_flex().w_full().flex_wrap().gap_1p5();
    if report.markers.is_empty() {
        marker_chips = marker_chips.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("기록된 시점이 없어요. 우측 상단 '시점 기록' 버튼으로 추가하세요."),
        );
    } else {
        for m in report.markers.iter().take(12) {
            let active = st.selected_marker_id == Some(m.id);
            let marker_id = m.id;
            let label = format!("{} · {}", m.label, short_utc_day(&m.at));
            marker_chips = marker_chips.child(
                Button::new(("cmp-marker", m.id as usize))
                    .label(label)
                    .small()
                    .map(|b| if active { b.primary() } else { b.outline() })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_comparison_marker(marker_id, cx);
                    })),
            );
        }
    }

    let mut day_chips = h_flex().flex_wrap().items_center().gap_2().child(
        div()
            .text_size(text_badge_size())
            .text_color(palette.text_muted)
            .child("전후 기간:"),
    );
    for d in [7_i64, 14, 30] {
        let active = st.comparison_days == d;
        day_chips = day_chips.child(
            Button::new(("cmp-days", d as usize))
                .label(format!("{d}일"))
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.monitoring_state.comparison_days = d;
                    if let Some(mid) = this.monitoring_state.selected_marker_id {
                        this.fetch_metrics_comparison(mid, d, cx);
                    }
                    cx.notify();
                })),
        );
    }

    let mut col = v_flex()
        .w_full()
        .gap_3()
        .child(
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
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("비교 시점 선택"),
                )
                .child(marker_chips)
                .child(day_chips),
        );

    if st.selected_marker_id.is_none() {
        col = col.child(status_banner("비교할 시점을 선택하세요.", false, palette));
        return col.into_any_element();
    }
    if st.comparison_loading {
        col = col.child(status_banner("비교 결과를 불러오는 중…", false, palette));
        return col.into_any_element();
    }
    if let Some(err) = &st.comparison_error {
        col = col.child(status_banner(
            format!("비교를 불러오지 못했어요: {err}"),
            true,
            palette,
        ));
        return col.into_any_element();
    }
    let Some(cmp) = st
        .comparison_report
        .as_ref()
        .and_then(|r| r.comparison.as_ref())
    else {
        col = col.child(status_banner("비교 결과가 없어요.", false, palette));
        return col.into_any_element();
    };

    let period_cards = h_flex()
        .w_full()
        .gap_3()
        .child(
            v_flex()
                .flex_1()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_3()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("이전"),
                )
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(format!(
                            "{} ~ {}",
                            cmp.before.start.get(..10).unwrap_or(&cmp.before.start),
                            cmp.before.end.get(..10).unwrap_or(&cmp.before.end)
                        )),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_3()
                .gap_1()
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_sm()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("이후"),
                        )
                        .when(!cmp.complete, |r| {
                            r.child(pill_badge("관측 중", PillTone::Info, palette, None))
                        }),
                )
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(format!(
                            "{} ~ {}",
                            cmp.after.start.get(..10).unwrap_or(&cmp.after.start),
                            cmp.after.end.get(..10).unwrap_or(&cmp.after.end)
                        )),
                ),
        );

    let tool = st.metrics_tool;
    let mut rows = v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .bg(palette.grey.s50)
                .px_3()
                .py_2()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child(div().flex_1().child("지표"))
                .child(div().w(rems(10.0)).text_right().child("이전"))
                .child(div().w(rems(10.0)).text_right().child("이후")),
        );

    for spec in TREND_METRIC_SPECS {
        let series_list = spec.series_for(tool);
        if series_list.len() > 1 {
            let mut label_tools = v_flex().gap_0p5().items_end();
            let mut before_col = v_flex().w(rems(10.0)).gap_0p5().items_end();
            let mut after_col = v_flex().w(rems(10.0)).gap_0p5().items_end();
            for s in &series_list {
                let before_v = cmp.before.value_of(&s.key);
                let after_v = cmp.after.value_of(&s.key);
                let before_n = cmp.before.sample_of(&s.key);
                let after_n = cmp.after.sample_of(&s.key);
                let compact = spec.unit == MetricsUnit::Tokens;
                label_tools = label_tools.child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(s.label),
                );
                before_col = before_col.child(
                    h_flex()
                        .gap_1()
                        .items_baseline()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .font_semibold()
                                .text_color(if before_n < 10 && spec.unit != MetricsUnit::Count {
                                    palette.text_muted
                                } else {
                                    palette.text_main
                                })
                                .child(format_metric_value(before_v, spec.unit, compact)),
                        )
                        .child(
                            div()
                                .text_size(rems(0.6875))
                                .text_color(palette.text_muted)
                                .child(format!("n={before_n}")),
                        ),
                );
                after_col = after_col.child(
                    h_flex()
                        .gap_1()
                        .items_baseline()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .font_semibold()
                                .text_color(if after_n < 10 && spec.unit != MetricsUnit::Count {
                                    palette.text_muted
                                } else {
                                    palette.text_main
                                })
                                .child(format_metric_value(after_v, spec.unit, compact)),
                        )
                        .child(
                            div()
                                .text_size(rems(0.6875))
                                .text_color(palette.text_muted)
                                .child(format!("n={after_n}")),
                        ),
                );
            }
            rows = rows.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(palette.border)
                    .text_size(text_secondary_size())
                    .child(
                        h_flex()
                            .flex_1()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .pr_2()
                            .child(div().font_medium().text_color(palette.text_main).child(spec.label))
                            .child(label_tools),
                    )
                    .child(before_col)
                    .child(after_col),
            );
        } else {
            let s = &series_list[0];
            let before_v = cmp.before.value_of(&s.key);
            let after_v = cmp.after.value_of(&s.key);
            let before_n = cmp.before.sample_of(&s.key);
            let after_n = cmp.after.sample_of(&s.key);
            let row_label = if spec.total_only && tool != MetricsToolFilter::All {
                format!("{} (전체만)", spec.label)
            } else {
                spec.label.to_string()
            };
            let before_low = before_n < 10 && spec.unit != MetricsUnit::Count;
            let after_low = after_n < 10 && spec.unit != MetricsUnit::Count;
            rows = rows.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(palette.border)
                    .text_size(text_secondary_size())
                    .child(div().flex_1().font_medium().text_color(palette.text_main).child(row_label))
                    .child(
                        v_flex()
                            .w(rems(10.0))
                            .items_end()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .font_semibold()
                                            .text_color(if before_low {
                                                palette.text_muted
                                            } else {
                                                palette.text_main
                                            })
                                            .child(format_metric_value(before_v, spec.unit, false)),
                                    )
                                    .when(before_low, |r| {
                                        r.child(low_sample_badge(
                                            format!("cmp-low-b-{}", s.key),
                                            before_n,
                                            palette,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(format!("n={before_n}")),
                            ),
                    )
                    .child(
                        v_flex()
                            .w(rems(10.0))
                            .items_end()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .font_semibold()
                                            .text_color(if after_low {
                                                palette.text_muted
                                            } else {
                                                palette.text_main
                                            })
                                            .child(format_metric_value(after_v, spec.unit, false)),
                                    )
                                    .when(after_low, |r| {
                                        r.child(low_sample_badge(
                                            format!("cmp-low-a-{}", s.key),
                                            after_n,
                                            palette,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(format!("n={after_n}")),
                            ),
                    ),
            );
        }
    }

    col.child(period_cards).child(rows).into_any_element()
}

fn render_metrics_cicd(
    shell: &DesktopShell,
    report: &MetricsReport,
    buckets: &[MetricPeriod],
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;
    let Some(ci) = report.period.ci.as_ref() else {
        return status_banner(
            "아직 GitHub Actions 실행을 받아 오지 않았어요. tick이 10분마다 가져와요.",
            false,
            palette,
        );
    };
    if ci.status != "ok" {
        let msg = match ci.status.as_str() {
            "pending" => "아직 GitHub Actions 실행을 받아 오지 않았어요. tick이 10분마다 가져와요.".to_string(),
            "no_repos" => "GitHub 레포가 연결된 레포가 없어 CI / CD 시간을 비워 뒀어요.".to_string(),
            "not_connected" => "GitHub를 연결하지 않아 CI / CD 시간을 비워 뒀어요.".to_string(),
            _ => format!(
                "GitHub Actions 실행을 가져오지 못했어요. {}",
                ci.message.as_deref().unwrap_or("")
            ),
        };
        return status_banner(msg, ci.status == "api", palette);
    }

    let tool = st.metrics_tool;
    let measure_specs = ci_measure_specs_for(tool);

    let mut table = v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .bg(palette.grey.s50)
                .px_3()
                .py_2()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child(div().flex_1().child("지표"))
                .child(div().w(rems(5.5)).text_right().child("평균"))
                .child(div().w(rems(5.5)).text_right().child("p50"))
                .child(div().w(rems(5.5)).text_right().child("p75"))
                .child(div().w(rems(5.5)).text_right().child("p99"))
                .child(div().w(rems(6.0)).text_right().child("표본")),
        );

    let chosen = measure_specs
        .iter()
        .find(|spec| spec.id == st.selected_ci_key)
        .unwrap_or(&measure_specs[0]);

    for spec in &measure_specs {
        let stats = ci.measures.get(&spec.id);
        let selected = chosen.id == spec.id;
        table = table.child(ci_stats_row(
            &spec.label,
            stats,
            spec.unit,
            spec.sample_unit,
            selected,
            palette,
            Some(spec.id.clone()),
            cx,
        ));
    }

    for wf in &ci.workflows {
        let wf_stats = wf.as_stats();
        let label = format!("{} · {}", wf.repo, wf.workflow);
        table = table.child(ci_stats_row(
            &label,
            Some(&wf_stats),
            MetricsUnit::Minutes,
            "실행",
            false,
            palette,
            None,
            cx,
        ));
    }

    let is_compare_base_ci = tool == MetricsToolFilter::Compare
        && matches!(
            chosen.id.as_str(),
            "ci_per_ticket" | "ci_queue_per_ticket" | "ci_runs_per_ticket"
        );
    let chart_el = if is_compare_base_ci {
        let ticks: Vec<String> = buckets.iter().map(|b| short_utc_day(&b.start)).collect();
        let chart_series: Vec<(&str, Hsla, Vec<Option<f64>>)> = tp_core::METRICS_COMPARE_TOOLS
            .iter()
            .map(|&(suffix, label)| {
                let tool_key = format!("{}_{}", chosen.id, suffix);
                let vals = buckets
                    .iter()
                    .map(|b| {
                        b.ci.as_ref()
                            .and_then(|c| c.measures.get(&tool_key))
                            .and_then(|s| s.mean)
                    })
                    .collect();
                (label, tool_series_color(Some(suffix), palette), vals)
            })
            .collect();
        render_grouped_bar_chart(&ticks, &chart_series, chosen.unit, 120.0, palette)
    } else {
        let points: Vec<(String, Option<f64>)> = buckets
            .iter()
            .map(|b| {
                let v = b
                    .ci
                    .as_ref()
                    .and_then(|c| c.measures.get(&chosen.id))
                    .and_then(|s| s.mean);
                (short_utc_day(&b.start), v)
            })
            .collect();
        render_bar_chart(&points, chosen.unit, palette.primary, 120.0, palette)
    };

    v_flex()
        .w_full()
        .gap_3()
        .when(tool != MetricsToolFilter::All, |col| {
            col.child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child("CD와 워크플로별 시간은 도구로 나누지 않은 전체 값이에요."),
            )
        })
        .when(!ci.failed.is_empty(), |col| {
            col.child(status_banner(
                format!("최근 수집 실패 레포: {}", ci.failed.join(", ")),
                true,
                palette,
            ))
        })
        .child(table)
        .child(
            v_flex()
                .w_full()
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_4()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child(if is_compare_base_ci {
                            format!("{} · 도구 비교 일별 평균 추이", chosen.label)
                        } else {
                            format!("{} · 일별 평균 추이", chosen.label)
                        }),
                )
                .child(chart_el),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn ci_stats_row(
    label: &str,
    stats: Option<&CiStats>,
    unit: MetricsUnit,
    sample_unit: &str,
    selected: bool,
    palette: &TpPalette,
    select_key: Option<String>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let row = h_flex()
        .w_full()
        .items_center()
        .px_3()
        .py_2()
        .border_t_1()
        .border_color(palette.border)
        .when(selected, |r| r.bg(palette.primary_scale.s50))
        .text_size(text_secondary_size())
        .child(div().flex_1().font_medium().text_color(palette.text_main).child(label.to_string()))
        .child(
            div()
                .w(rems(5.5))
                .text_right()
                .text_color(palette.text_main)
                .child(format_metric_value(stats.and_then(|s| s.mean), unit, false)),
        )
        .child(
            div()
                .w(rems(5.5))
                .text_right()
                .text_color(palette.text_main)
                .child(format_metric_value(stats.and_then(|s| s.p50), unit, false)),
        )
        .child(
            div()
                .w(rems(5.5))
                .text_right()
                .text_color(palette.text_main)
                .child(format_metric_value(stats.and_then(|s| s.p75), unit, false)),
        )
        .child(
            div()
                .w(rems(5.5))
                .text_right()
                .text_color(palette.text_main)
                .child(format_metric_value(stats.and_then(|s| s.p99), unit, false)),
        )
        .child(
            div()
                .w(rems(6.0))
                .text_right()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(format!(
                    "{sample_unit} {}개",
                    format_int_commas(stats.map(|s| s.n).unwrap_or(0))
                )),
        );
    if let Some(k_click) = select_key {
        div()
            .id(SharedString::from(format!("ci-row-{label}")))
            .cursor_pointer()
            .hover(|s| s.bg(palette.grey.s50))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.monitoring_state.selected_ci_key = k_click.clone();
                cx.notify();
            }))
            .child(row)
            .into_any_element()
    } else {
        row.into_any_element()
    }
}

fn render_chat_compactions_tab(
    shell: &DesktopShell,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;

    let mut period_group = h_flex().flex_wrap().gap_1p5();
    for p in CompactionPeriod::ALL {
        let active = *p == st.compaction_period;
        let next = *p;
        period_group = period_group.child(
            Button::new(("comp-period", next as usize))
                .label(next.label())
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.monitoring_state.compaction_period = next;
                    this.fetch_chat_compactions_data(cx);
                    cx.notify();
                })),
        );
    }

    let mode_group = h_flex()
        .flex_wrap()
        .gap_1p5()
        .child(
            Button::new("comp-mode-trends")
                .label("추이")
                .small()
                .map(|b| {
                    if st.compaction_view == CompactionsViewMode::Trends {
                        b.primary()
                    } else {
                        b.outline()
                    }
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.monitoring_state.compaction_view = CompactionsViewMode::Trends;
                    cx.notify();
                })),
        )
        .child(
            Button::new("comp-mode-records")
                .label("압축 기록")
                .small()
                .map(|b| {
                    if st.compaction_view == CompactionsViewMode::Records {
                        b.primary()
                    } else {
                        b.outline()
                    }
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.monitoring_state.compaction_view = CompactionsViewMode::Records;
                    cx.notify();
                })),
        );

    let mut col = v_flex().w_full().gap_3().child(
        h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(period_group)
            .child(mode_group),
    );

    if let Some(err) = &st.compactions_error {
        col = col.child(status_banner(
            format!("압축 기록을 불러오지 못했어요: {err}"),
            true,
            palette,
        ));
        return col.into_any_element();
    }
    if st.compactions_loading && !st.compactions_loaded {
        col = col.child(status_banner("압축 기록을 불러오는 중…", false, palette));
        return col.into_any_element();
    }

    let summary = summarize_compactions(&st.compactions);
    let summary_cards = h_flex()
        .w_full()
        .flex_wrap()
        .gap_3()
        .child(kpi_mini_card(
            "압축 횟수",
            format!("{}회", format_int_commas(summary.total as i64)),
            format!("성공 {}회 · 실패 {}회", summary.successes, summary.failures),
            palette,
        ))
        .child(kpi_mini_card(
            "압축 비용",
            summary
                .cost_tokens
                .map(format_int_commas)
                .unwrap_or_else(|| "—".to_string()),
            if summary.missing_cost > 0 {
                format!("토큰 · 미기록 {}회", summary.missing_cost)
            } else {
                "토큰".to_string()
            },
            palette,
        ))
        .child(kpi_mini_card(
            "추정 순절감량",
            summary
                .net_savings_tokens
                .map(format_signed_int_commas)
                .unwrap_or_else(|| "—".to_string()),
            if summary.missing_estimate > 0 {
                format!("토큰 · 추정 불가 {}회", summary.missing_estimate)
            } else {
                "토큰".to_string()
            },
            palette,
        ))
        .child(kpi_mini_card(
            "후속 대화 없음",
            format!("{}회", format_int_commas(summary.no_followup as i64)),
            format!(
                "비용 {} 토큰",
                summary
                    .no_followup_cost_tokens
                    .map(format_int_commas)
                    .unwrap_or_else(|| "—".to_string())
            ),
            palette,
        ))
        .child({
            let r = st.compactions_resets.as_ref();
            let total = r.map(|x| x.total).unwrap_or(0);
            let manual = r.map(|x| x.manual).unwrap_or(0);
            let auto = r.map(|x| x.auto).unwrap_or(0);
            let mut detail = format!("수동 {manual}회 · 자동 {auto}회");
            if let Some(avg) = r.and_then(|x| x.avg_before_context_tokens) {
                detail.push_str(&format!(" · 평균 {} 토큰", format_int_commas(avg)));
            }
            kpi_mini_card(
                "세션 리셋",
                format!("{}회", format_int_commas(total)),
                detail,
                palette,
            )
        })
        .child({
            let b = st.compactions_btw.as_ref();
            let total = b.map(|x| x.total).unwrap_or(0);
            let fork = b.map(|x| x.fork).unwrap_or(0);
            let light = b.map(|x| x.lightweight).unwrap_or(0);
            let value = if total > 0 {
                let fp = b
                    .and_then(|x| x.fork_ratio)
                    .map(|r| format!("{}%", (r * 100.0).round() as i64))
                    .unwrap_or_else(|| "—".to_string());
                let lp = b
                    .and_then(|x| x.lightweight_ratio)
                    .map(|r| format!("{}%", (r * 100.0).round() as i64))
                    .unwrap_or_else(|| "—".to_string());
                format!("포크 {fp} · 폴백 {lp}")
            } else {
                "0회".to_string()
            };
            let detail = if total > 0 {
                let total_tok = b
                    .and_then(|x| x.total_tokens)
                    .map(format_int_commas)
                    .unwrap_or_else(|| "—".to_string());
                let non_cache = b
                    .and_then(|x| x.non_cache_tokens)
                    .map(format_int_commas)
                    .unwrap_or_else(|| "—".to_string());
                format!(
                    "총 {}회 (포크 {fork} · 폴백 {light}) · 토큰 {total_tok} (캐시 제외 {non_cache})",
                    format_int_commas(total)
                )
            } else {
                "포크 0회 · 초경량 폴백 0회".to_string()
            };
            kpi_mini_card("/btw 포크 · 폴백", value, detail, palette)
        });

    col = col.child(summary_cards);

    if st.compactions.is_empty() {
        col = col.child(status_banner("이 기간에 완료된 압축이 없어요.", false, palette));
        return col.into_any_element();
    }

    if st.compaction_view == CompactionsViewMode::Trends {
        let buckets = bucket_compactions(&st.compactions, st.compaction_period);
        let count_pts: Vec<(String, Option<f64>)> = buckets
            .iter()
            .map(|b| (b.label.clone(), Some(b.count as f64)))
            .collect();
        let save_pts: Vec<(String, Option<f64>)> = buckets
            .iter()
            .map(|b| (b.label.clone(), Some(b.net_savings_tokens as f64)))
            .collect();
        col = col.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap_3()
                .child(
                    v_flex()
                        .w(rems(24.0))
                        .flex_grow(1.0)
                        .rounded_xl()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .p_4()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("압축 횟수"),
                        )
                        .child(render_bar_chart(
                            &count_pts,
                            MetricsUnit::Count,
                            palette.primary,
                            120.0,
                            palette,
                        )),
                )
                .child(
                    v_flex()
                        .w(rems(24.0))
                        .flex_grow(1.0)
                        .rounded_xl()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .p_4()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("추정 순절감량 (토큰)"),
                        )
                        .child(render_bar_chart(
                            &save_pts,
                            MetricsUnit::Tokens,
                            palette.success.s500,
                            120.0,
                            palette,
                        )),
                ),
        );
    } else {
        let mut table = v_flex()
            .w_full()
            .rounded_xl()
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .bg(palette.grey.s50)
                    .px_3()
                    .py_2()
                    .text_size(text_badge_size())
                    .font_semibold()
                    .text_color(palette.text_muted)
                    .child(div().flex_1().child("대화"))
                    .child(div().w(rems(8.0)).child("상태"))
                    .child(div().w(rems(7.0)).text_right().child("압축 비용"))
                    .child(div().w(rems(7.5)).text_right().child("순절감량")),
            );
        for row in &st.compactions {
            let title = row
                .title
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("제목 없는 대화");
            let selected = st.selected_compaction_id == Some(row.id);
            let rid = row.id;
            table = table.child(
                div()
                    .id(("comp-row", row.id as usize))
                    .cursor_pointer()
                    .border_t_1()
                    .border_color(palette.border)
                    .when(selected, |d| d.bg(palette.primary_scale.s50))
                    .hover(|s| s.bg(palette.grey.s50))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.monitoring_state.selected_compaction_id =
                            if this.monitoring_state.selected_compaction_id == Some(rid) {
                                None
                            } else {
                                Some(rid)
                            };
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .px_3()
                            .py_2()
                            .text_size(text_secondary_size())
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .font_medium()
                                            .text_color(palette.text_main)
                                            .truncate()
                                            .child(title.to_string()),
                                    )
                                    .child(
                                        div()
                                            .text_size(text_badge_size())
                                            .text_color(palette.text_muted)
                                            .child(format_relative_time(&row.finished_at)),
                                    ),
                            )
                            .child(
                                div().w(rems(8.0)).child(pill_badge(
                                    if row.failed {
                                        "실패"
                                    } else if !row.continued {
                                        "성공 · 후속없음"
                                    } else {
                                        "성공"
                                    },
                                    if row.failed {
                                        PillTone::Danger
                                    } else {
                                        PillTone::Success
                                    },
                                    palette,
                                    None,
                                )),
                            )
                            .child(
                                div()
                                    .w(rems(7.0))
                                    .text_right()
                                    .text_color(palette.text_main)
                                    .child(
                                        row.cost_tokens
                                            .map(format_int_commas)
                                            .unwrap_or_else(|| "—".to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .w(rems(7.5))
                                    .text_right()
                                    .font_semibold()
                                    .text_color(palette.text_main)
                                    .child(
                                        row.net_savings_tokens
                                            .map(format_signed_int_commas)
                                            .unwrap_or_else(|| "—".to_string()),
                                    ),
                            ),
                    ),
            );
            if selected {
                table = table.child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap_4()
                        .px_4()
                        .py_2p5()
                        .bg(palette.grey.s50)
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(format!(
                            "압축 전: {}",
                            row.before_context_tokens
                                .map(format_int_commas)
                                .unwrap_or_else(|| "—".to_string())
                        ))
                        .child(format!(
                            "압축 후 첫 턴: {}",
                            row.first_context_tokens
                                .map(format_int_commas)
                                .unwrap_or_else(|| "—".to_string())
                        ))
                        .child(format!(
                            "첫 턴 절감: {}",
                            row.first_savings_tokens
                                .map(format_signed_int_commas)
                                .unwrap_or_else(|| "—".to_string())
                        ))
                        .child(format!("측정 턴: {}/{}턴", row.measured, row.turns)),
                );
            }
        }
        col = col.child(table);
    }

    col.into_any_element()
}

fn render_mark_modal(
    shell: &DesktopShell,
    palette: &TpPalette,
    mark_label_input: &Entity<InputState>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;
    div()
        .rounded_xl()
        .border_1()
        .border_color(palette.primary)
        .bg(palette.surface)
        .p_4()
        .child(
            v_flex()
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
                                .child("시점 기록"),
                        )
                        .child(
                            Button::new("mark-modal-close")
                                .icon(IconName::Close)
                                .small()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.monitoring_state.mark_modal_open = false;
                                    this.monitoring_state.mark_error = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child("시점 이름 (예: brief에 screenshot 사용법 추가)"),
                )
                .child(Input::new(mark_label_input).small())
                .when_some(st.mark_error.as_ref(), |col, err| {
                    col.child(
                        div()
                            .text_size(text_badge_size())
                            .text_color(palette.danger.s700)
                            .child(err.clone()),
                    )
                })
                .child(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("mark-cancel")
                                .label("취소")
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.monitoring_state.mark_modal_open = false;
                                    this.monitoring_state.mark_error = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("mark-submit")
                                .label(if st.mark_busy { "기록 중…" } else { "기록" })
                                .primary()
                                .disabled(st.mark_busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_metric_marker(window, cx);
                                })),
                        ),
                ),
        )
        .into_any_element()
}

// ------------------------------------------------------------ Bar Chart Helper

fn tool_series_color(tool_suffix: Option<&str>, palette: &TpPalette) -> Hsla {
    match tool_suffix {
        Some("codex") => palette.primary,
        Some("claude") => palette.warning.s500,
        Some("agy") => palette.info.s500,
        _ => palette.primary,
    }
}

fn render_grouped_bar_chart(
    ticks: &[String],
    series: &[(&'static str, Hsla, Vec<Option<f64>>)],
    unit: MetricsUnit,
    height_px: f32,
    palette: &TpPalette,
) -> AnyElement {
    let has_any_value = series
        .iter()
        .any(|(_, _, vals)| vals.iter().any(Option::is_some));
    let max_val = series
        .iter()
        .flat_map(|(_, _, vals)| vals.iter().filter_map(|v| *v))
        .map(f64::abs)
        .fold(0.0_f64, f64::max);

    if ticks.is_empty() || !has_any_value {
        return div()
            .w_full()
            .h(px(height_px))
            .rounded_lg()
            .bg(palette.grey.s50)
            .flex()
            .items_center()
            .justify_center()
            .text_size(text_badge_size())
            .text_color(palette.text_muted)
            .child("표시할 추이 데이터가 없어요.")
            .into_any_element();
    }

    let scale_max = max_val.max(1e-9);
    let step = (ticks.len() / 6).max(1);
    let mut groups = h_flex()
        .w_full()
        .h(px(height_px))
        .items_end()
        .gap(px(4.0))
        .px_2()
        .pt_3()
        .pb_1()
        .rounded_lg()
        .bg(palette.grey.s50);

    for idx in 0..ticks.len() {
        let mut group = h_flex().flex_1().min_w(px(6.0)).items_end().gap(px(1.0));
        for (_, color, vals) in series {
            let value = vals.get(idx).copied().flatten();
            let frac = value
                .map(|v| (v.abs() / scale_max).clamp(0.04, 1.0))
                .unwrap_or(0.0);
            let h = if value.is_some() {
                ((height_px - 22.0) * frac as f32).max(4.0)
            } else {
                2.0
            };
            let fill = if let Some(v) = value {
                if v < 0.0 {
                    palette.danger.s500
                } else {
                    *color
                }
            } else {
                hsla(0.0, 0.0, 0.5, 0.15)
            };
            group = group.child(div().flex_1().min_w(px(2.0)).h(px(h)).rounded_t_sm().bg(fill));
        }
        groups = groups.child(group);
    }

    let mut legend = h_flex().gap_2p5().items_center().flex_wrap();
    for (label, color, _) in series {
        legend = legend.child(
            h_flex()
                .gap_1()
                .items_center()
                .child(div().size(px(7.0)).rounded_full().bg(*color))
                .child(
                    div()
                        .text_size(rems(0.6875))
                        .text_color(palette.text_muted)
                        .child(*label),
                ),
        );
    }

    let mut labels = h_flex()
        .w_full()
        .justify_between()
        .px_1()
        .text_size(rems(0.6875))
        .text_color(palette.text_muted);
    for (idx, tick) in ticks.iter().enumerate() {
        if idx == 0 || idx + 1 == ticks.len() || idx % step == 0 {
            labels = labels.child(div().child(tick.clone()));
        }
    }

    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(legend)
                .child(
                    div()
                        .text_size(rems(0.6875))
                        .text_color(palette.text_muted)
                        .child(format!(
                            "최대 {} · {}개 구간",
                            format_metric_value(Some(max_val), unit, true),
                            ticks.len()
                        )),
                ),
        )
        .child(groups)
        .child(labels)
        .into_any_element()
}

fn render_bar_chart(
    points: &[(String, Option<f64>)],
    unit: MetricsUnit,
    bar_color: Hsla,
    height_px: f32,
    palette: &TpPalette,
) -> AnyElement {
    let has_any_value = points.iter().any(|(_, v)| v.is_some());
    let max_val = points
        .iter()
        .filter_map(|(_, v)| *v)
        .map(f64::abs)
        .fold(0.0_f64, f64::max);

    if points.is_empty() || !has_any_value {
        return div()
            .w_full()
            .h(px(height_px))
            .rounded_lg()
            .bg(palette.grey.s50)
            .flex()
            .items_center()
            .justify_center()
            .text_size(text_badge_size())
            .text_color(palette.text_muted)
            .child("표시할 추이 데이터가 없어요.")
            .into_any_element();
    }

    let scale_max = max_val.max(1e-9);
    let step = (points.len() / 6).max(1);
    let mut bars = h_flex()
        .w_full()
        .h(px(height_px))
        .items_end()
        .gap(px(3.0))
        .px_2()
        .pt_3()
        .pb_1()
        .rounded_lg()
        .bg(palette.grey.s50);

    for (_, value) in points {
        let frac = value
            .map(|v| (v.abs() / scale_max).clamp(0.04, 1.0))
            .unwrap_or(0.0);
        let h = if value.is_some() {
            ((height_px - 22.0) * frac as f32).max(4.0)
        } else {
            2.0
        };
        let fill = if let Some(v) = value {
            if *v < 0.0 {
                palette.danger.s500
            } else {
                bar_color
            }
        } else {
            hsla(0.0, 0.0, 0.5, 0.15)
        };
        bars = bars.child(
            div()
                .flex_1()
                .min_w(px(3.0))
                .h(px(h))
                .rounded_t_sm()
                .bg(fill),
        );
    }

    let mut labels = h_flex()
        .w_full()
        .justify_between()
        .px_1()
        .text_size(rems(0.6875))
        .text_color(palette.text_muted);
    for (idx, (tick, _)) in points.iter().enumerate() {
        if idx == 0 || idx + 1 == points.len() || idx % step == 0 {
            labels = labels.child(div().child(tick.clone()));
        }
    }

    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .text_size(rems(0.6875))
                .text_color(palette.text_muted)
                .child(format!("최대 {}", format_metric_value(Some(max_val), unit, true)))
                .child(format!("{}개 구간", points.len())),
        )
        .child(bars)
        .child(labels)
        .into_any_element()
}

// ------------------------------------------------------------ Reviews

fn render_reviews_section(
    shell: &DesktopShell,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;

    let mut ticket_by_gid: HashMap<&str, (&str, &str)> = HashMap::new();
    let mut pr_by_url: HashMap<&str, (i64, &str)> = HashMap::new();
    if let Some(ds) = shell.dashboard_state.as_ref() {
        for t in &ds.tickets {
            ticket_by_gid.insert(t.gid.as_str(), (t.key.as_str(), t.name.as_str()));
        }
        for p in &ds.prs {
            pr_by_url.insert(p.url.as_str(), (p.number, p.title.as_deref().unwrap_or("")));
        }
    }

    let mut filters = h_flex().w_full().flex_wrap().items_center().justify_between().gap_2();
    let mut chip_row = h_flex().flex_wrap().gap_2();
    for &filter_verdict in REVIEW_VERDICT_FILTERS {
        let active = st.review_verdict_filter == filter_verdict;
        let (key, label) = match filter_verdict {
            None => ("all", "전체"),
            Some(v) => (v.as_str(), review_verdict_meta(v).0),
        };
        chip_row = chip_row.child(
            Button::new(SharedString::from(format!("rev-filter-{key}")))
                .label(label)
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.monitoring_state.review_verdict_filter = filter_verdict;
                    cx.notify();
                })),
        );
    }
    filters = filters.child(chip_row).child(
        Button::new("reviews-refresh")
            .icon(IconName::RefreshCw)
            .label("새로고침")
            .ghost()
            .disabled(st.reviews_loading)
            .on_click(cx.listener(|this, _, _, cx| {
                this.fetch_monitoring_reviews(cx);
            })),
    );

    let mut col = v_flex()
        .w_full()
        .gap_3()
        .child(
            div()
                .text_xl()
                .font_bold()
                .text_color(palette.text_main)
                .child("리뷰어"),
        )
        .child(filters);

    if let Some(err) = &st.reviews_error {
        col = col.child(status_banner(format!("불러오기 실패: {err}"), true, palette));
    }
    if st.reviews_loading && !st.reviews_loaded {
        return col
            .child(status_banner("리뷰를 불러오는 중…", false, palette))
            .into_any_element();
    }

    let filtered: Vec<&Review> = st
        .reviews
        .iter()
        .filter(|r| match st.review_verdict_filter {
            None => true,
            Some(expected) => ReviewVerdict::parse(&r.verdict) == Some(expected),
        })
        .collect();

    if filtered.is_empty() {
        return col
            .child(status_banner("표시할 리뷰가 없어요.", false, palette))
            .into_any_element();
    }

    for rev in filtered {
        let (verdict_label, pill_tone) = verdict_meta(&rev.verdict)
            .map(|(l, t)| (l, crate::board_view::tone_to_pill(t)))
            .unwrap_or((rev.verdict.as_str(), PillTone::Neutral));
        let ticket_key = rev
            .ticket_gid
            .as_deref()
            .and_then(|g| ticket_by_gid.get(g))
            .map(|(k, _)| *k)
            .unwrap_or("");
        let pr_info = pr_by_url.get(rev.pr_url.as_str()).copied();
        let sha_short = rev
            .head_sha
            .as_deref()
            .map(|s| s.get(..7).unwrap_or(s))
            .unwrap_or("");
        let expanded = st.expanded_review_ids.contains(&rev.id);
        let rev_id = rev.id;
        let pr_url = rev.pr_url.clone();
        let comment_url = rev.comment_url.clone();

        let mut meta_row = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(pill_badge(verdict_label, pill_tone, palette, None))
            .when(!ticket_key.is_empty(), |r| {
                r.child(
                    div()
                        .text_sm()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child(ticket_key.to_string()),
                )
            })
            .when_some(pr_info, |r, (_, title)| {
                r.when(!title.is_empty(), |r| {
                    r.child(
                        div()
                            .text_sm()
                            .text_color(palette.text_main)
                            .child(title.to_string()),
                    )
                })
            })
            .when(!pr_url.is_empty(), |r| {
                let pr_label = pr_info
                    .map(|(num, _)| num)
                    .or_else(|| pr_number_from_url(&pr_url))
                    .map(|num| format!("PR #{num}"))
                    .unwrap_or_else(|| "PR 열기".to_string());
                r.child(
                    Button::new(("rev-pr", rev.id as usize))
                        .label(pr_label)
                        .small()
                        .link()
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.open_url(&pr_url);
                        })),
                )
            });

        if let Some(curl) = comment_url {
            meta_row = meta_row.child(
                Button::new(("rev-comment", rev.id as usize))
                    .label("코멘트")
                    .small()
                    .link()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.open_url(&curl);
                    })),
            );
        } else {
            meta_row = meta_row.child(pill_badge("미게시", PillTone::Warning, palette, None));
        }

        meta_row = meta_row.child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(format!(
                    "{sha_short} · {}",
                    format_relative_time(&rev.created_at)
                )),
        );

        col = col.child(
            v_flex()
                .w_full()
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_4()
                .gap_2()
                .child(meta_row)
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_main)
                        .child(format!("요약: {}", rev.summary)),
                )
                .child(
                    h_flex().child(
                        Button::new(("rev-toggle", rev.id as usize))
                            .label(if expanded {
                                "전체 리뷰 접기"
                            } else {
                                "전체 리뷰 보기"
                            })
                            .small()
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.monitoring_state.expanded_review_ids.remove(&rev_id) {
                                    this.monitoring_state.expanded_review_ids.insert(rev_id);
                                }
                                cx.notify();
                            })),
                    ),
                )
                .when(expanded, |card| {
                    card.child(
                        div()
                            .w_full()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.grey.s50)
                            .p_3()
                            .text_size(text_badge_size())
                            .text_color(palette.text_main)
                            .child(rev.body.clone()),
                    )
                }),
        );
    }

    col.into_any_element()
}

// ------------------------------------------------------------ Log

fn event_kind_tone(kind: &str) -> PillTone {
    match kind {
        "error" | "violation" | "agent_timeout" | "agent_limit" => PillTone::Danger,
        "dispatch" | "tagged" | "asana_write" => PillTone::Info,
        "stage" => PillTone::Success,
        _ => PillTone::Neutral,
    }
}

fn render_log_section(
    shell: &DesktopShell,
    palette: &TpPalette,
    log_search_input: &Entity<InputState>,
    role: Option<MonitoringRole>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;

    let role_events: Vec<&EventRow> = st
        .events
        .iter()
        .filter(|e| role.is_none_or(|r| event_matches_role(r, e)))
        .collect();

    let mut kinds: BTreeSet<&str> = BTreeSet::new();
    for ev in &role_events {
        if !ev.kind.is_empty() {
            kinds.insert(ev.kind.as_str());
        }
    }
    let active_kind = if !st.event_kind_filter.is_empty() && kinds.contains(st.event_kind_filter.as_str()) {
        st.event_kind_filter.as_str()
    } else {
        ""
    };

    let mut kind_row = h_flex().flex_wrap().gap_1().child(
        Button::new("log-kind-all")
            .label("전체")
            .small()
            .map(|b| {
                if active_kind.is_empty() {
                    b.primary()
                } else {
                    b.outline()
                }
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.monitoring_state.event_kind_filter.clear();
                cx.notify();
            })),
    );
    for k in kinds {
        let active = active_kind == k;
        let next = k.to_string();
        kind_row = kind_row.child(
            Button::new(SharedString::from(format!("log-kind-{k}")))
                .label(k.to_string())
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.monitoring_state.event_kind_filter = next.clone();
                    cx.notify();
                })),
        );
    }

    let query = st.event_search.trim().to_lowercase();
    let ticket_key_by_gid: HashMap<&str, &str> = shell
        .dashboard_state
        .as_ref()
        .map(|ds| {
            ds.tickets
                .iter()
                .map(|t| (t.gid.as_str(), t.key.as_str()))
                .collect()
        })
        .unwrap_or_default();

    let filtered_events: Vec<&EventRow> = role_events
        .into_iter()
        .filter(|e| {
            if !active_kind.is_empty() && e.kind != active_kind {
                return false;
            }
            if query.is_empty() {
                return true;
            }
            let tkey = e
                .ticket_gid
                .as_deref()
                .and_then(|g| ticket_key_by_gid.get(g))
                .copied()
                .unwrap_or("");
            e.message.to_lowercase().contains(&query)
                || e.kind.to_lowercase().contains(&query)
                || e.actor
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&query)
                || tkey.to_lowercase().contains(&query)
        })
        .take(200)
        .collect();

    let mut event_table = v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .bg(palette.grey.s50)
                .px_3()
                .py_2()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child(div().w(rems(8.0)).child("시각"))
                .child(div().w(rems(8.0)).child("종류"))
                .child(div().w(rems(6.5)).child("누가"))
                .child(div().flex_1().child("내용")),
        );

    if st.events_loading && !st.events_loaded {
        event_table = event_table.child(
            div()
                .p_4()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("이벤트를 불러오는 중…"),
        );
    } else if filtered_events.is_empty() {
        let empty_msg = match role {
            Some(r) if st.event_kind_filter.is_empty() && query.is_empty() => {
                format!("최근 이벤트 중 {} 이벤트가 없어요.", r.label())
            }
            _ => "일치하는 이벤트가 없어요.".to_string(),
        };
        event_table = event_table.child(
            div()
                .p_4()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child(empty_msg),
        );
    } else {
        for ev in filtered_events {
            let tkey = ev
                .ticket_gid
                .as_deref()
                .and_then(|g| ticket_key_by_gid.get(g))
                .copied();
            event_table = event_table.child(
                h_flex()
                    .w_full()
                    .items_start()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(palette.border)
                    .text_size(text_secondary_size())
                    .child(
                        div()
                            .w(rems(8.0))
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .child(format_relative_time(&ev.ts)),
                    )
                    .child(
                        div()
                            .w(rems(8.0))
                            .child(pill_badge(
                                ev.kind.clone(),
                                event_kind_tone(&ev.kind),
                                palette,
                                None,
                            )),
                    )
                    .child(
                        div()
                            .w(rems(6.5))
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .truncate()
                            .child(ev.actor.as_deref().unwrap_or("tp").to_string()),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .gap_1p5()
                            .when_some(tkey, |r, k| {
                                r.child(pill_badge(k, PillTone::Primary, palette, None))
                            })
                            .child(div().text_color(palette.text_main).child(ev.message.clone())),
                    ),
            );
        }
    }

    // Tick automations section
    let tick_section = render_tick_automations_table(shell, palette, role);

    let title = role.map(MonitoringRole::label).unwrap_or("전체 로그");

    v_flex()
        .w_full()
        .gap_3()
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap_2()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xl()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child(title),
                )
                .child(
                    Button::new("log-refresh")
                        .icon(IconName::RefreshCw)
                        .label("새로고침")
                        .ghost()
                        .disabled(st.events_loading)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fetch_monitoring_log_data(cx);
                        })),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(div().w(rems(16.0)).child(Input::new(log_search_input).small()))
                .child(kind_row),
        )
        .when_some(st.events_error.as_ref(), |col, err| {
            col.child(status_banner(format!("이벤트 불러오기 실패: {err}"), true, palette))
        })
        .child(event_table)
        .child(tick_section)
        .into_any_element()
}

fn render_tick_automations_table(
    shell: &DesktopShell,
    palette: &TpPalette,
    role: Option<MonitoringRole>,
) -> AnyElement {
    let st = &shell.monitoring_state;
    let mut section = v_flex().w_full().gap_2().pt_2().child(
        div()
            .text_base()
            .font_bold()
            .text_color(palette.text_main)
            .child("자동화 (tp tick)"),
    );

    if let Some(err) = &st.tick_automations_error {
        return section
            .child(status_banner(format!("불러오기 실패: {err}"), true, palette))
            .into_any_element();
    }
    let Some(snap) = st.tick_automations.as_ref() else {
        return section
            .child(status_banner("불러오는 중…", false, palette))
            .into_any_element();
    };
    if let Some(err) = &snap.error
        && snap.automations.is_empty()
    {
        return section
            .child(status_banner(err.clone(), false, palette))
            .into_any_element();
    }

    let list: Vec<_> = snap
        .automations
        .iter()
        .filter(|a| {
            a.name.to_lowercase().contains("ticket-pilot")
                && role.is_none_or(|r| automation_matches_role(r, &a.name))
        })
        .collect();
    if list.is_empty() {
        return section
            .child(status_banner(
                snap.error
                    .as_deref()
                    .unwrap_or("toothpaste automation이 없어요."),
                false,
                palette,
            ))
            .into_any_element();
    }

    let usage_map: HashMap<&str, &tp_core::TickAutomationUsage> = snap
        .items
        .iter()
        .filter_map(|i| {
            i.usage_summary
                .as_ref()
                .map(|u| (i.automation_id.as_str(), u))
        })
        .collect();

    let mut table = v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .bg(palette.grey.s50)
                .px_3()
                .py_2()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child(div().flex_1().child("이름"))
                .child(div().w(rems(8.0)).child("주기"))
                .child(div().w(rems(5.0)).child("상태"))
                .child(div().w(rems(10.0)).child("마지막 실행"))
                .child(div().w(rems(7.5)).text_right().child("실행 기록")),
        );

    for item in list {
        let u = usage_map.get(item.id.as_str()).copied();
        let last_at = format_timestamp_value(item.last_run_at.as_ref());
        let runs_text = format!(
            "{}회 · ${:.2}",
            u.and_then(|x| x.known_runs).unwrap_or(0),
            u.and_then(|x| x.estimated_cost_usd).unwrap_or(0.0)
        );
        table = table.child(
            h_flex()
                .w_full()
                .items_center()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(palette.border)
                .text_size(text_secondary_size())
                .child(div().flex_1().font_medium().text_color(palette.text_main).child(item.name.clone()))
                .child(
                    div()
                        .w(rems(8.0))
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .truncate()
                        .child(item.rrule.clone()),
                )
                .child(div().w(rems(5.0)).child(pill_badge(
                    if item.enabled { "켜짐" } else { "꺼짐" },
                    if item.enabled {
                        PillTone::Success
                    } else {
                        PillTone::Neutral
                    },
                    palette,
                    None,
                )))
                .child(
                    div()
                        .w(rems(10.0))
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(if last_at == "-" {
                            "-".to_string()
                        } else {
                            format_relative_time(&last_at)
                        }),
                )
                .child(
                    div()
                        .w(rems(7.5))
                        .text_right()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(runs_text),
                ),
        );
    }

    section = section.child(table);
    if let Some(cap) = &snap.captured_at {
        section = section.child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(format!("스냅샷 {}", format_relative_time(cap))),
        );
    }
    section.into_any_element()
}

// ------------------------------------------------------------ System Jobs

fn status_str_to_pill(s: &str) -> PillTone {
    match s {
        "success" => PillTone::Success,
        "danger" => PillTone::Danger,
        "warning" => PillTone::Warning,
        "info" => PillTone::Info,
        _ => PillTone::Neutral,
    }
}

fn render_system_jobs_section(
    shell: &DesktopShell,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;
    let sources = [("", "전체"), ("launchd", "launchd"), ("cron", "cron"), ("codex", "Codex 앱")];

    let all_jobs = st
        .system_jobs
        .as_ref()
        .map(|s| s.jobs.as_slice())
        .unwrap_or(&[]);
    let hidden_count = all_jobs.iter().filter(|j| j.app_item).count();

    let mut filter_bar = h_flex().w_full().flex_wrap().items_center().justify_between().gap_2();
    let mut left_controls = h_flex().flex_wrap().items_center().gap_1p5();
    for (src, label) in sources {
        let active = st.system_jobs_source == src;
        let count = all_jobs
            .iter()
            .filter(|j| (st.system_jobs_show_apps || !j.app_item) && (src.is_empty() || j.source == src))
            .count();
        let next = src.to_string();
        left_controls = left_controls.child(
            Button::new(SharedString::from(format!(
                "sysjob-src-{}",
                if src.is_empty() { "all" } else { src }
            )))
                .label(format!("{label} ({count})"))
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.monitoring_state.system_jobs_source = next.clone();
                    cx.notify();
                })),
        );
    }
    left_controls = left_controls.child(
        Button::new("sysjob-toggle-apps")
            .label(if st.system_jobs_show_apps {
                format!("앱 설치 항목 숨기기 ({hidden_count})")
            } else {
                format!("앱 설치 항목도 보기 ({hidden_count})")
            })
            .small()
            .ghost()
            .on_click(cx.listener(|this, _, _, cx| {
                this.monitoring_state.system_jobs_show_apps =
                    !this.monitoring_state.system_jobs_show_apps;
                cx.notify();
            })),
    );

    let collected = st
        .system_jobs
        .as_ref()
        .map(|d| format!("수집 {}", format_relative_time(&d.collected_at)))
        .unwrap_or_default();

    filter_bar = filter_bar.child(left_controls).child(
        h_flex()
            .items_center()
            .gap_2()
            .when(!collected.is_empty(), |r| {
                r.child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(collected),
                )
            })
            .child(
                Button::new("sysjobs-refresh")
                    .icon(IconName::RefreshCw)
                    .label("다시 수집")
                    .ghost()
                    .disabled(st.system_jobs_loading)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.fetch_system_jobs_data(cx);
                    })),
            ),
    );

    let mut col = v_flex()
        .w_full()
        .gap_3()
        .child(
            div()
                .text_xl()
                .font_bold()
                .text_color(palette.text_main)
                .child("시스템 자동화"),
        )
        .child(filter_bar);

    if let Some(err) = &st.system_jobs_error {
        col = col.child(status_banner(format!("불러오지 못했어요: {err}"), true, palette));
    }
    if let Some(resp) = &st.system_jobs {
        for e in &resp.errors {
            col = col.child(status_banner(e.clone(), true, palette));
        }
    }

    if st.system_jobs.is_none() {
        if st.system_jobs_error.is_none() {
            col = col.child(status_banner("시스템 자동화를 불러오는 중…", false, palette));
        }
        return col.into_any_element();
    }

    let visible: Vec<&SystemJob> = all_jobs
        .iter()
        .filter(|j| {
            (st.system_jobs_show_apps || !j.app_item)
                && (st.system_jobs_source.is_empty() || j.source == st.system_jobs_source)
        })
        .collect();

    if visible.is_empty() {
        col = col.child(status_banner("해당하는 자동화가 없어요.", false, palette));
    } else {
        let mut table = v_flex()
            .w_full()
            .rounded_xl()
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .bg(palette.grey.s50)
                    .px_3()
                    .py_2()
                    .text_size(text_badge_size())
                    .font_semibold()
                    .text_color(palette.text_muted)
                    .child(div().flex_1().child("이름"))
                    .child(div().w(rems(5.5)).child("종류"))
                    .child(div().w(rems(7.5)).child("주기"))
                    .child(div().w(rems(9.5)).child("상태"))
                    .child(div().w(rems(10.0)).child("로그")),
            );

        for job in visible {
            let (st_label, st_tone) = system_job_status_label(job);
            let selected = st.selected_job_id.as_deref() == Some(job.id.as_str());
            let mut log_buttons = h_flex().flex_wrap().gap_1();
            if job.logs.is_empty() {
                log_buttons = log_buttons.child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child("로그 없음"),
                );
            } else {
                for (idx, lf) in job.logs.iter().enumerate() {
                    let jid = job.id.clone();
                    log_buttons = log_buttons.child(
                        Button::new(SharedString::from(format!("sysjob-log-{}:{idx}", job.id)))
                            .label(format!("{} ({})", lf.label, format_byte_size(lf.size)))
                            .small()
                            .link()
                            .disabled(lf.size.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_system_job_log(jid.clone(), idx, cx);
                            })),
                    );
                }
            }

            table = table.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(palette.border)
                    .when(selected, |r| r.bg(palette.primary_scale.s50))
                    .text_size(text_secondary_size())
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_medium().text_color(palette.text_main).child(job.name.clone()))
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .truncate()
                                    .child(if job.command.is_empty() {
                                        job.file.clone()
                                    } else {
                                        job.command.clone()
                                    }),
                            ),
                    )
                    .child(div().w(rems(5.5)).child(pill_badge(
                        system_job_source_label(&job.source),
                        PillTone::Neutral,
                        palette,
                        None,
                    )))
                    .child(
                        div()
                            .w(rems(7.5))
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .truncate()
                            .child(job.schedule.clone()),
                    )
                    .child(div().w(rems(9.5)).child(pill_badge(
                        st_label,
                        status_str_to_pill(st_tone),
                        palette,
                        None,
                    )))
                    .child(div().w(rems(10.0)).child(log_buttons)),
            );
        }
        col = col.child(table);
    }

    if let Some(sel_id) = &st.selected_job_id
        && let Some(job) = all_jobs.iter().find(|j| j.id == *sel_id)
    {
        col = col.child(render_system_job_log_panel(shell, job, palette, cx));
    }

    col.into_any_element()
}

fn render_system_job_log_panel(
    shell: &DesktopShell,
    job: &SystemJob,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;
    let jid_refresh = job.id.clone();
    let idx_refresh = st.selected_job_log_index;

    let mut file_tabs = h_flex().gap_1p5().flex_wrap();
    if job.logs.len() > 1 {
        for (i, lf) in job.logs.iter().enumerate() {
            let jid = job.id.clone();
            let active = i == st.selected_job_log_index;
            file_tabs = file_tabs.child(
                Button::new(("sysjob-file", i))
                    .label(lf.label.clone())
                    .small()
                    .map(|b| if active { b.primary() } else { b.outline() })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_system_job_log(jid.clone(), i, cx);
                    })),
            );
        }
    }

    let log_text = if st.selected_job_log_loading && st.selected_job_log.is_none() {
        "불러오는 중…".to_string()
    } else if let Some(err) = &st.selected_job_log_error {
        format!("로그를 불러오지 못했어요: {err}")
    } else if let Some(l) = &st.selected_job_log {
        if let Some(e) = &l.error {
            e.clone()
        } else if l.log.is_empty() {
            "(비어 있음)".to_string()
        } else {
            l.log.clone()
        }
    } else {
        "로그 파일을 선택하세요.".to_string()
    };

    v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .gap_2p5()
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap_2()
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_base().font_bold().text_color(palette.text_main).child(job.name.clone()))
                        .child(pill_badge(
                            system_job_source_label(&job.source),
                            PillTone::Neutral,
                            palette,
                            None,
                        )),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("sysjob-log-refresh")
                                .icon(IconName::RefreshCw)
                                .label("새로고침")
                                .ghost()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_system_job_log(jid_refresh.clone(), idx_refresh, cx);
                                })),
                        )
                        .child(
                            Button::new("sysjob-log-close")
                                .label("닫기")
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.monitoring_state.selected_job_id = None;
                                    this.monitoring_state.selected_job_log = None;
                                    this.monitoring_state.selected_job_log_error = None;
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .when(job.logs.len() > 1, |c| c.child(file_tabs))
        .when_some(st.selected_job_log.as_ref(), |c, l| {
            c.child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child(format!(
                        "{} · {}{}",
                        l.path,
                        format_byte_size(l.size),
                        if l.truncated {
                            " · 마지막 64KB만 표시"
                        } else {
                            ""
                        }
                    )),
            )
        })
        .child(
            div()
                .id("sysjob-log-body")
                .w_full()
                .max_h(rems(24.0))
                .overflow_y_scrollbar()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .p_3()
                .text_size(text_badge_size())
                .text_color(palette.text_main)
                .child(log_text),
        )
        .into_any_element()
}

// ------------------------------------------------------------ Settings History

fn render_history_section(
    shell: &DesktopShell,
    palette: &TpPalette,
    scope_search_input: &Entity<InputState>,
    date_from_input: &Entity<InputState>,
    date_to_input: &Entity<InputState>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.monitoring_state;

    let all_scopes = available_config_history_scopes(
        &st.history_rows,
        st.history_kind,
        &st.history_scope,
        "",
    );
    let scopes = available_config_history_scopes(
        &st.history_rows,
        st.history_kind,
        &st.history_scope,
        &st.history_scope_search,
    );
    let actors = available_config_history_actors(&st.history_rows);

    let filter = ConfigHistoryFilter {
        kind: st.history_kind,
        scope: st.history_scope.clone(),
        actor: st.history_actor.clone(),
        date_range: st.history_date_range,
        date_from: st.history_date_from.clone(),
        date_to: st.history_date_to.clone(),
    };
    let shown = filter_config_history(&st.history_rows, &filter, chrono::Utc::now());
    let page = paginate_config_history(&shown, st.history_page, CONFIG_HISTORY_PAGE_SIZE);

    let has_custom_dates =
        !st.history_date_from.trim().is_empty() || !st.history_date_to.trim().is_empty();
    let parsed_date_from = parse_history_date_ymd(&st.history_date_from);
    let parsed_date_to = parse_history_date_ymd(&st.history_date_to);
    let date_from_invalid = !st.history_date_from.trim().is_empty() && parsed_date_from.is_none();
    let date_to_invalid = !st.history_date_to.trim().is_empty() && parsed_date_to.is_none();
    let date_range_inverted = matches!(
        (parsed_date_from, parsed_date_to),
        (Some(from), Some(to)) if from > to
    );

    let mut kind_row = h_flex().flex_wrap().gap_1p5();
    for k in ConfigHistoryKind::ALL {
        let active = *k == st.history_kind;
        let next = *k;
        kind_row = kind_row.child(
            Button::new(("hist-kind", next as usize))
                .label(next.label())
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.monitoring_state.history_kind = next;
                    this.monitoring_state.history_scope.clear();
                    this.monitoring_state.history_page = 0;
                    cx.notify();
                })),
        );
    }

    let mut date_row = h_flex().flex_wrap().items_center().gap_1();
    for dr in HistoryDateRange::ALL {
        let active = *dr == st.history_date_range && !has_custom_dates;
        let next = *dr;
        date_row = date_row.child(
            Button::new(("hist-date", next as usize))
                .label(next.label())
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.monitoring_state.history_date_range = next;
                    this.monitoring_state.history_date_from.clear();
                    this.monitoring_state.history_date_to.clear();
                    this.monitoring_state.history_page = 0;
                    this.monitoring_history_date_from_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    this.monitoring_history_date_to_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    cx.notify();
                })),
        );
    }

    let custom_date_row = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_size(text_badge_size())
                .font_medium()
                .text_color(palette.text_muted)
                .child("기간 직접 지정:"),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child("부터"),
                )
                .child(div().w(rems(8.5)).child(Input::new(date_from_input))),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child("까지"),
                )
                .child(div().w(rems(8.5)).child(Input::new(date_to_input))),
        )
        .when(has_custom_dates, |row| {
            row.child(
                Button::new("hist-date-clear")
                    .label("기간 초기화")
                    .small()
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.monitoring_state.history_date_from.clear();
                        this.monitoring_state.history_date_to.clear();
                        this.monitoring_state.history_page = 0;
                        this.monitoring_history_date_from_input
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        this.monitoring_history_date_to_input
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        cx.notify();
                    })),
            )
        })
        .when(date_from_invalid || date_to_invalid, |row| {
            row.child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.warning.s700)
                    .child("YYYY-MM-DD 형식으로 입력하세요"),
            )
        })
        .when(date_range_inverted, |row| {
            row.child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.warning.s700)
                    .child("시작일이 종료일보다 늦어요"),
            )
        });

    let mut actor_row = h_flex().flex_wrap().gap_1().child(
        Button::new("hist-actor-all")
            .label("전체 변경자")
            .small()
            .map(|b| {
                if st.history_actor.is_empty() {
                    b.primary()
                } else {
                    b.outline()
                }
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.monitoring_state.history_actor.clear();
                this.monitoring_state.history_page = 0;
                cx.notify();
            })),
    );
    for (idx, a) in actors.into_iter().enumerate() {
        let active = st.history_actor == a;
        let label = config_actor_label(&a).to_string();
        let next = a.clone();
        actor_row = actor_row.child(
            Button::new(("hist-actor", idx))
                .label(label)
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.monitoring_state.history_actor = next.clone();
                    this.monitoring_state.history_page = 0;
                    cx.notify();
                })),
        );
    }

    let scope_count_label = if st.history_scope_search.trim().is_empty() {
        format!("대상 ({}개)", all_scopes.len())
    } else {
        format!("대상 ({} / {}개)", scopes.len(), all_scopes.len())
    };
    let scope_header = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_size(text_badge_size())
                .font_medium()
                .text_color(palette.text_muted)
                .child(scope_count_label),
        )
        .child(div().w(rems(13.0)).child(Input::new(scope_search_input)))
        .when(!st.history_scope.is_empty(), |row| {
            row.child(
                div()
                    .text_size(text_badge_size())
                    .font_medium()
                    .text_color(palette.primary_scale.s700)
                    .child(format!("선택됨: {}", st.history_scope)),
            )
        });

    let mut scope_chips = h_flex().flex_wrap().gap_1().child(
        Button::new("hist-scope-all")
            .label("전체 대상")
            .small()
            .map(|b| {
                if st.history_scope.is_empty() {
                    b.primary()
                } else {
                    b.outline()
                }
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.monitoring_state.history_scope.clear();
                this.monitoring_state.history_page = 0;
                cx.notify();
            })),
    );
    for (idx, s) in scopes.into_iter().enumerate() {
        let active = st.history_scope == s;
        let next = s.clone();
        scope_chips = scope_chips.child(
            Button::new(("hist-scope", idx))
                .label(s)
                .small()
                .map(|b| if active { b.primary() } else { b.outline() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.monitoring_state.history_scope = next.clone();
                    this.monitoring_state.history_page = 0;
                    cx.notify();
                })),
        );
    }
    let scope_section = v_flex()
        .w_full()
        .gap_1p5()
        .child(scope_header)
        .child(
            div()
                .id("hist-scope-scroll")
                .w_full()
                .max_h(rems(8.5))
                .overflow_y_scrollbar()
                .child(scope_chips),
        );

    let mut col = v_flex()
        .w_full()
        .gap_3()
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap_2()
                .items_center()
                .justify_between()
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            div()
                                .text_xl()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("설정 이력"),
                        )
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child("전역, 저장소, 프로젝트 설정이 바뀐 기록이에요."),
                        ),
                )
                .child(
                    Button::new("hist-refresh")
                        .icon(IconName::RefreshCw)
                        .label("새로고침")
                        .ghost()
                        .disabled(st.history_loading)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fetch_config_history_data(cx);
                        })),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_3()
                .gap_2()
                .child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(kind_row)
                        .child(date_row)
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(format!("{} / {}개", shown.len(), st.history_rows.len())),
                        ),
                )
                .child(custom_date_row)
                .child(actor_row)
                .child(scope_section),
        );

    if let Some(err) = &st.history_error {
        col = col.child(status_banner(format!("불러오지 못했어요: {err}"), true, palette));
        return col.into_any_element();
    }
    if st.history_loading && !st.history_loaded {
        return col
            .child(status_banner("설정 이력을 불러오는 중…", false, palette))
            .into_any_element();
    }

    if shown.is_empty() {
        return col
            .child(status_banner("아직 바뀐 적이 없어요.", false, palette))
            .into_any_element();
    }

    let mut table = v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .bg(palette.grey.s50)
                .px_3()
                .py_2()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child(div().w(rems(7.5)).child("시각"))
                .child(div().w(rems(6.0)).child("누가"))
                .child(div().w(rems(9.0)).child("범위"))
                .child(div().w(rems(10.0)).child("항목"))
                .child(div().flex_1().child("이전 → 새 값")),
        );

    for row in page.rows {
        table = table.child(
            h_flex()
                .w_full()
                .items_start()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(palette.border)
                .text_size(text_badge_size())
                .child(
                    div()
                        .w(rems(7.5))
                        .text_color(palette.text_muted)
                        .child(format_relative_time(&row.ts)),
                )
                .child(
                    div()
                        .w(rems(6.0))
                        .text_color(palette.text_main)
                        .child(config_actor_label(&row.actor).to_string()),
                )
                .child(
                    div()
                        .w(rems(9.0))
                        .text_color(palette.text_muted)
                        .truncate()
                        .child(row.scope.clone()),
                )
                .child(
                    div()
                        .w(rems(10.0))
                        .font_semibold()
                        .text_color(palette.text_main)
                        .truncate()
                        .child(row.key.clone()),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .flex_wrap()
                        .gap_1()
                        .child(
                            div()
                                .text_color(palette.danger.s700)
                                .child(format_config_value(&row.old)),
                        )
                        .child(div().text_color(palette.text_muted).child("→"))
                        .child(
                            div()
                                .text_color(palette.success.s700)
                                .child(format_config_value(&row.new)),
                        ),
                ),
        );
    }

    let current_page = page.page;
    let last_page = page.total_pages.saturating_sub(1);
    let pagination_bar = (page.total_pages > 1).then(|| {
        h_flex()
            .w_full()
            .flex_wrap()
            .gap_2()
            .items_center()
            .justify_between()
            .rounded_xl()
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .px_3()
            .py_2()
            .child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child(format!(
                        "{}–{} / {}개 · {} / {} 페이지",
                        page.start_index + 1,
                        page.end_index,
                        page.total_rows,
                        page.page + 1,
                        page.total_pages
                    )),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("hist-page-first")
                            .label("처음")
                            .small()
                            .outline()
                            .disabled(!page.has_prev())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.monitoring_state.history_page = 0;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("hist-page-prev")
                            .label("이전")
                            .small()
                            .outline()
                            .disabled(!page.has_prev())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.monitoring_state.history_page = current_page.saturating_sub(1);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("hist-page-next")
                            .label("다음")
                            .small()
                            .outline()
                            .disabled(!page.has_next())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.monitoring_state.history_page =
                                    (current_page + 1).min(last_page);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("hist-page-last")
                            .label("끝")
                            .small()
                            .outline()
                            .disabled(!page.has_next())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.monitoring_state.history_page = last_page;
                                cx.notify();
                            })),
                    ),
            )
    });

    col.child(table)
        .when_some(pagination_bar, |c, bar| c.child(bar))
        .into_any_element()
}

// ------------------------------------------------------------ Shared UI Helpers

fn kpi_mini_card(
    label: &str,
    value: String,
    detail: String,
    palette: &TpPalette,
) -> AnyElement {
    v_flex()
        .w(rems(13.0))
        .flex_grow(1.0)
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_3()
        .gap_1()
        .child(
            div()
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child(label.to_string()),
        )
        .child(div().text_xl().font_bold().text_color(palette.text_main).child(value))
        .child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(detail),
        )
        .into_any_element()
}

fn status_banner(text: impl Into<String>, is_error: bool, palette: &TpPalette) -> AnyElement {
    div()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(if is_error {
            palette.danger.s300
        } else {
            palette.border
        })
        .bg(if is_error {
            palette.danger.s50
        } else {
            palette.surface
        })
        .p_4()
        .text_size(text_secondary_size())
        .text_color(if is_error {
            palette.danger.s700
        } else {
            palette.text_muted
        })
        .child(text.into())
        .into_any_element()
}
