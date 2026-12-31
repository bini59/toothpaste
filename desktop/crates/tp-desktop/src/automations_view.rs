use crate::board_view::tone_to_pill;
use crate::shell::DesktopShell;
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{
    PillTone, format_relative_time, pill_badge, server_color_badge, text_badge_size,
    text_secondary_size, toggle_switch, toggle_switch_disabled,
};
use chrono::{DateTime, Local, Utc};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use std::collections::BTreeSet;
use tp_core::{
    BUILDER_CREATE_EXAMPLES, BUILDER_EDIT_EXAMPLES, CRON_PRESETS, DEFAULT_ROUTINE_TIMEOUT_MIN,
    DEFAULT_ROUTINE_TIMEZONE, RequestSeq, Routine, RoutineBuilderBusy, RoutineBuilderChat,
    RoutineBuilderMessage, RoutineDraft, RoutineNotifyMode, RoutineRun, RoutineRunDetailResponse,
    RoutineRunStatus, RoutineScheduleKind, RoutineScheduleSpec, RoutineStats, ServerProfile,
    WEEKDAY_LABELS, format_duration_korean, format_routine_schedule,
    format_routine_schedule_preview, parse_hhmm, preview_cron_next_run, routine_target_label,
    split_cron_fields, strip_routine_draft_fences, validate_cron_expr, validate_routine_draft,
};

pub const ROUTINE_RUNS_PAGE_LIMIT: u32 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutineBuilderMode {
    Create,
    Edit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoutineBuilderPaneMode {
    #[default]
    Chat,
    Direct,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AutomationsSubView {
    #[default]
    List,
    Detail {
        routine_id: String,
    },
    Builder {
        mode: RoutineBuilderMode,
        routine_id: Option<String>,
    },
    Runs,
    RunDetail {
        routine_id: String,
        run_id: i64,
    },
}

#[derive(Debug, Clone)]
pub struct RoutineFormFields {
    pub enabled: bool,
    pub schedule_kind: RoutineScheduleKind,
    pub interval_unit_hour: bool,
    pub days: Vec<u8>,
    pub project_id: String,
    pub repo: String,
    pub notify_mode: RoutineNotifyMode,
}

impl Default for RoutineFormFields {
    fn default() -> Self {
        Self {
            enabled: true,
            schedule_kind: RoutineScheduleKind::Daily,
            interval_unit_hour: true,
            days: vec![1, 2, 3, 4, 5],
            project_id: String::new(),
            repo: String::new(),
            notify_mode: RoutineNotifyMode::Always,
        }
    }
}

pub struct RoutineInputs {
    pub name: Entity<InputState>,
    pub description: Entity<InputState>,
    pub interval: Entity<InputState>,
    pub time: Entity<InputState>,
    pub cron_min: Entity<InputState>,
    pub cron_hour: Entity<InputState>,
    pub cron_dom: Entity<InputState>,
    pub cron_mon: Entity<InputState>,
    pub cron_dow: Entity<InputState>,
    pub timezone: Entity<InputState>,
    pub timeout: Entity<InputState>,
    pub prompt: Entity<TextareaState>,
    pub builder_chat: Entity<TextareaState>,
}

impl RoutineInputs {
    pub fn new(window: &mut Window, cx: &mut Context<DesktopShell>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("예: 매일 오전 오픈 PR 요약"));
        let description = cx.new(|cx| {
            InputState::new(window, cx).placeholder("무엇을 점검하고 보고하는 루틴인지 간단히 적어 주세요")
        });
        let interval = cx.new(|cx| InputState::new(window, cx).placeholder("1").default_value("1"));
        let time = cx.new(|cx| InputState::new(window, cx).placeholder("09:00").default_value("09:00"));
        let cron_min = cx.new(|cx| InputState::new(window, cx).placeholder("0").default_value("0"));
        let cron_hour = cx.new(|cx| InputState::new(window, cx).placeholder("9").default_value("9"));
        let cron_dom = cx.new(|cx| InputState::new(window, cx).placeholder("*").default_value("*"));
        let cron_mon = cx.new(|cx| InputState::new(window, cx).placeholder("*").default_value("*"));
        let cron_dow = cx.new(|cx| InputState::new(window, cx).placeholder("1-5").default_value("1-5"));
        let timezone = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(DEFAULT_ROUTINE_TIMEZONE)
                .default_value(DEFAULT_ROUTINE_TIMEZONE)
        });
        let timeout = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("30")
                .default_value(DEFAULT_ROUTINE_TIMEOUT_MIN.to_string())
        });
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("에이전트가 주기적으로 수행할 점검·요약 지시를 입력하세요…")
                .submit_on_enter(false)
        });
        let builder_chat = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("원하는 자동화를 자연어로 설명하세요… (예: 평일 오전 9시에 열린 PR 요약)")
                .submit_on_enter(true)
        });
        Self {
            name,
            description,
            interval,
            time,
            cron_min,
            cron_hour,
            cron_dom,
            cron_mon,
            cron_dow,
            timezone,
            timeout,
            prompt,
            builder_chat,
        }
    }

    pub fn set_cron_expr(
        &self,
        expr: &str,
        window: &mut Window,
        cx: &mut Context<DesktopShell>,
    ) {
        let [m, h, dom, mon, dow] = split_cron_fields(expr);
        self.cron_min.update(cx, |s, cx| s.set_value(m, window, cx));
        self.cron_hour.update(cx, |s, cx| s.set_value(h, window, cx));
        self.cron_dom.update(cx, |s, cx| s.set_value(dom, window, cx));
        self.cron_mon.update(cx, |s, cx| s.set_value(mon, window, cx));
        self.cron_dow.update(cx, |s, cx| s.set_value(dow, window, cx));
    }

    pub fn cron_parts(&self, cx: &Context<DesktopShell>) -> [String; 5] {
        [
            self.cron_min.read(cx).value().trim().to_string(),
            self.cron_hour.read(cx).value().trim().to_string(),
            self.cron_dom.read(cx).value().trim().to_string(),
            self.cron_mon.read(cx).value().trim().to_string(),
            self.cron_dow.read(cx).value().trim().to_string(),
        ]
    }

    pub fn validate_cron_inputs(&self, cx: &Context<DesktopShell>) -> Result<String, String> {
        let parts = self.cron_parts(cx);
        for part in &parts {
            if part.is_empty() {
                return Err("5개 필드(분·시·일·월·요일)를 모두 입력해 주세요.".to_string());
            }
            if part.chars().any(char::is_whitespace) {
                return Err("각 Cron 칸에는 공백 없이 1개 필드만 입력해 주세요.".to_string());
            }
        }
        validate_cron_expr(&parts.join(" "))
    }

    pub fn hydrate_from_draft(
        &self,
        draft: &RoutineDraft,
        fields: &mut RoutineFormFields,
        window: &mut Window,
        cx: &mut Context<DesktopShell>,
    ) {
        fields.enabled = draft.enabled.unwrap_or(true);
        fields.schedule_kind = draft.schedule_kind;
        fields.project_id = draft.project_id.clone().unwrap_or_default();
        fields.repo = draft.repo.clone().unwrap_or_default();
        fields.notify_mode = draft.notify_mode;

        let mut interval_str = "1".to_string();
        let mut unit_hour = true;
        if let Some(mins) = draft.schedule_spec.every_min.filter(|m| *m >= 1) {
            if mins >= 60 && mins % 60 == 0 {
                unit_hour = true;
                interval_str = (mins / 60).to_string();
            } else {
                unit_hour = false;
                interval_str = mins.to_string();
            }
        }
        fields.interval_unit_hour = unit_hour;

        let time_str = match (draft.schedule_spec.hour, draft.schedule_spec.minute) {
            (Some(h), Some(m)) if h <= 23 && m <= 59 => format!("{h:02}:{m:02}"),
            _ => "09:00".to_string(),
        };

        if let Some(days) = draft.schedule_spec.days.as_ref().filter(|d| !d.is_empty()) {
            let mut clean: Vec<u8> = days.iter().copied().filter(|d| *d <= 6).collect();
            clean.sort_unstable();
            clean.dedup();
            if !clean.is_empty() {
                fields.days = clean;
            }
        }
        let cron_str = draft
            .schedule_spec
            .expr
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "0 9 * * 1-5".to_string());
        let tz_str = if draft.timezone.trim().is_empty() {
            DEFAULT_ROUTINE_TIMEZONE.to_string()
        } else {
            draft.timezone.clone()
        };
        let timeout_str = if draft.timeout_min > 0 {
            draft.timeout_min.to_string()
        } else {
            DEFAULT_ROUTINE_TIMEOUT_MIN.to_string()
        };

        self.name
            .update(cx, |s, cx| s.set_value(draft.name.clone(), window, cx));
        self.description.update(cx, |s, cx| {
            s.set_value(draft.description.clone(), window, cx)
        });
        self.interval
            .update(cx, |s, cx| s.set_value(interval_str, window, cx));
        self.time
            .update(cx, |s, cx| s.set_value(time_str, window, cx));
        self.set_cron_expr(&cron_str, window, cx);
        self.timezone
            .update(cx, |s, cx| s.set_value(tz_str, window, cx));
        self.timeout
            .update(cx, |s, cx| s.set_value(timeout_str, window, cx));
        self.prompt
            .update(cx, |s, cx| s.set_value(draft.prompt.clone(), window, cx));
    }

    pub fn reset_empty(
        &self,
        fields: &mut RoutineFormFields,
        window: &mut Window,
        cx: &mut Context<DesktopShell>,
    ) {
        *fields = RoutineFormFields::default();
        self.name.update(cx, |s, cx| s.set_value("", window, cx));
        self.description
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.interval
            .update(cx, |s, cx| s.set_value("1", window, cx));
        self.time
            .update(cx, |s, cx| s.set_value("09:00", window, cx));
        self.set_cron_expr("0 9 * * 1-5", window, cx);
        self.timezone.update(cx, |s, cx| {
            s.set_value(DEFAULT_ROUTINE_TIMEZONE, window, cx)
        });
        self.timeout.update(cx, |s, cx| {
            s.set_value(DEFAULT_ROUTINE_TIMEOUT_MIN.to_string(), window, cx)
        });
        self.prompt.update(cx, |s, cx| s.set_value("", window, cx));
        self.builder_chat
            .update(cx, |s, cx| s.set_value("", window, cx));
    }

    pub fn build_schedule_spec(
        &self,
        fields: &RoutineFormFields,
        cx: &Context<DesktopShell>,
    ) -> Result<RoutineScheduleSpec, String> {
        match fields.schedule_kind {
            RoutineScheduleKind::Interval => {
                let raw = self.interval.read(cx).value().trim().to_string();
                let n: u32 = raw
                    .parse()
                    .map_err(|_| "실행 간격은 1 이상의 정수로 입력해 주세요.".to_string())?;
                if n == 0 {
                    return Err("실행 간격은 1 이상의 정수로 입력해 주세요.".to_string());
                }
                let mins = if fields.interval_unit_hour {
                    n.saturating_mul(60)
                } else {
                    n
                };
                if mins > tp_core::MAX_ROUTINE_INTERVAL_MIN {
                    return Err("실행 간격은 1~525,600분 사이로 입력해 주세요.".to_string());
                }
                Ok(RoutineScheduleSpec::interval(mins))
            }
            RoutineScheduleKind::Daily => {
                let raw = self.time.read(cx).value().to_string();
                let (h, m) = parse_hhmm(&raw)
                    .ok_or_else(|| "실행 시각을 HH:MM 형식으로 입력해 주세요.".to_string())?;
                Ok(RoutineScheduleSpec::daily(h, m))
            }
            RoutineScheduleKind::Weekly => {
                let raw = self.time.read(cx).value().to_string();
                let (h, m) = parse_hhmm(&raw)
                    .ok_or_else(|| "실행 시각을 HH:MM 형식으로 입력해 주세요.".to_string())?;
                if fields.days.is_empty() {
                    return Err("실행할 요일을 최소 1개 선택해 주세요.".to_string());
                }
                Ok(RoutineScheduleSpec::weekly(fields.days.clone(), h, m))
            }
            RoutineScheduleKind::Cron => {
                let norm = self.validate_cron_inputs(cx)?;
                let tz = self.timezone.read(cx).value().to_string();
                preview_cron_next_run(&norm, &tz, Utc::now())?;
                Ok(RoutineScheduleSpec::cron(norm))
            }
        }
    }

    pub fn build_draft(
        &self,
        fields: &RoutineFormFields,
        cx: &Context<DesktopShell>,
    ) -> Result<RoutineDraft, String> {
        let schedule_spec = self.build_schedule_spec(fields, cx)?;
        let timeout_raw = self.timeout.read(cx).value().trim().to_string();
        let timeout_min: u32 = timeout_raw
            .parse()
            .map_err(|_| "제한 시간은 1~120분 사이 정수로 입력해 주세요.".to_string())?;
        let draft = RoutineDraft {
            name: self.name.read(cx).value().trim().to_string(),
            description: self.description.read(cx).value().trim().to_string(),
            schedule_kind: fields.schedule_kind,
            schedule_spec,
            timezone: self.timezone.read(cx).value().trim().to_string(),
            project_id: (!fields.project_id.trim().is_empty()).then(|| fields.project_id.clone()),
            repo: (!fields.repo.trim().is_empty()).then(|| fields.repo.clone()),
            notify_mode: fields.notify_mode,
            timeout_min,
            prompt: self.prompt.read(cx).value().trim().to_string(),
            enabled: Some(fields.enabled),
            agent: None,
        };
        validate_routine_draft(&draft)?;
        Ok(draft)
    }

    pub fn schedule_preview(
        &self,
        fields: &RoutineFormFields,
        cx: &Context<DesktopShell>,
    ) -> Result<String, String> {
        let spec = self.build_schedule_spec(fields, cx)?;
        let tz = self.timezone.read(cx).value().to_string();
        format_routine_schedule_preview(fields.schedule_kind, &spec, &tz)
    }
}

#[derive(Debug, Clone, Default)]
pub struct AutomationsViewState {
    pub sub_view: AutomationsSubView,
    pub routines: Vec<Routine>,
    pub stats: RoutineStats,
    pub routines_loading: bool,
    pub routines_loaded: bool,
    pub routines_error: Option<String>,
    pub busy_routine_id: Option<String>,
    pub confirm_delete_id: Option<String>,
    pub action_notice: Option<String>,
    pub action_error: Option<String>,

    // Routine detail
    pub detail_routine: Option<Routine>,
    pub detail_runs: Vec<RoutineRun>,
    pub detail_loading: bool,
    pub detail_error: Option<String>,

    // Runs monitoring
    pub runs_filter_routine_id: String,
    pub runs_filter_status: Option<RoutineRunStatus>,
    pub runs_offset: u32,
    pub runs_total: usize,
    pub runs: Vec<RoutineRun>,
    pub runs_loading: bool,
    pub runs_error: Option<String>,

    // Run detail
    pub run_detail: Option<RoutineRunDetailResponse>,
    pub run_detail_loading: bool,
    pub run_detail_error: Option<String>,
    pub run_log_open: bool,
    pub run_stopping: bool,

    // Builder
    pub builder_pane_mode: RoutineBuilderPaneMode,
    pub builder_chat_id: Option<String>,
    pub builder_chat: Option<RoutineBuilderChat>,
    pub builder_messages: Vec<RoutineBuilderMessage>,
    pub builder_busy: Option<RoutineBuilderBusy>,
    pub builder_sending: bool,
    pub builder_stopping: bool,
    pub builder_error: Option<String>,
    pub builder_notice: Option<String>,
    pub builder_saving: bool,
    pub builder_validation_error: Option<String>,
    pub builder_save_error: Option<String>,
    pub form: RoutineFormFields,
    pub last_applied_draft: Option<RoutineDraft>,
    pub pending_hydrate_draft: Option<RoutineDraft>,
    pub builder_poll_req: RequestSeq,
}

impl AutomationsViewState {
    pub fn reset_for_profile_switch(&mut self) {
        let mut poll_req = std::mem::take(&mut self.builder_poll_req);
        poll_req.invalidate();
        *self = Self {
            builder_poll_req: poll_req,
            ..Self::default()
        };
    }

    pub fn is_builder_busy(&self) -> bool {
        self.builder_sending
            || self.builder_busy.is_some()
            || self.builder_chat.as_ref().is_some_and(|c| c.running)
    }
}

fn format_local_dt(raw: Option<&str>) -> String {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return "-".to_string();
    };
    let Ok(dt) = DateTime::parse_from_rfc3339(s) else {
        return s.to_string();
    };
    dt.with_timezone(&Local).format("%m-%d %H:%M").to_string()
}

fn format_next_run_ko(iso: Option<&str>, enabled: bool) -> String {
    if !enabled {
        return "비활성화됨".to_string();
    }
    let Some(s) = iso.map(str::trim).filter(|s| !s.is_empty()) else {
        return "-".to_string();
    };
    let Ok(dt) = DateTime::parse_from_rfc3339(s) else {
        return s.to_string();
    };
    let abs = dt.with_timezone(&Local).format("%m-%d %H:%M").to_string();
    let diff_min = (dt.with_timezone(&Utc) - Utc::now()).num_minutes();
    if diff_min <= 0 {
        format!("{abs} (곧 실행)")
    } else if diff_min < 60 {
        format!("{abs} ({diff_min}분 뒤)")
    } else if diff_min < 60 * 24 {
        format!("{abs} ({}시간 뒤)", (diff_min + 30) / 60)
    } else {
        abs
    }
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

pub fn render_automations_view(
    shell: &DesktopShell,
    active_profile: Option<&ServerProfile>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = TpTheme::global(cx).palette;
    let state = &shell.automations_state;
    let is_builder = matches!(state.sub_view, AutomationsSubView::Builder { .. });
    let active_runs_tab = matches!(
        state.sub_view,
        AutomationsSubView::Runs | AutomationsSubView::RunDetail { .. }
    );

    let header = h_flex()
        .justify_between()
        .items_center()
        .flex_wrap()
        .gap_3()
        .child(
            h_flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .text_size(rems(1.25))
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("자동화"),
                )
                .when_some(active_profile, |row, p| {
                    row.child(server_color_badge(&p.name, p.color, &palette))
                }),
        )
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    Button::new("auto-refresh-btn")
                        .label("새로고침")
                        .icon(IconName::RefreshCw)
                        .disabled(state.routines_loading || state.runs_loading || state.detail_loading)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.refresh_active_profile_meta();
                            this.refresh_current_automation_view(cx);
                        })),
                )
                .child(
                    Button::new("auto-new-btn")
                        .primary()
                        .label("새 자동화 만들기")
                        .icon(IconName::Plus)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_routine_builder(RoutineBuilderMode::Create, None, window, cx);
                        })),
                ),
        );

    let tabs = h_flex()
        .flex_wrap()
        .gap_2()
        .border_b_1()
        .border_color(palette.border)
        .pb_2()
        .child(
            Button::new("auto-tab-list")
                .when(!active_runs_tab && !is_builder, |b| b.primary())
                .label("내 자동화")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_automations_list(cx);
                })),
        )
        .child(
            Button::new("auto-tab-runs")
                .when(active_runs_tab && !is_builder, |b| b.primary())
                .label("실행 모니터링")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_automations_runs(cx);
                })),
        );

    let body = match &state.sub_view {
        AutomationsSubView::List => render_routine_list(shell, &palette, cx),
        AutomationsSubView::Detail { .. } => render_routine_detail(shell, &palette, cx),
        AutomationsSubView::Builder { mode, routine_id } => {
            render_routine_builder(shell, *mode, routine_id.as_deref(), &palette, cx)
        }
        AutomationsSubView::Runs => render_routine_runs(shell, &palette, cx),
        AutomationsSubView::RunDetail { routine_id, run_id } => {
            render_routine_run_detail(shell, routine_id, *run_id, &palette, cx)
        }
    };

    v_flex()
        .id("automations-scroll-root")
        .size_full()
        .overflow_y_scrollbar()
        .p_5()
        .gap_4()
        .child(header)
        .child(tabs)
        .when_some(state.action_notice.as_ref(), |col, msg| {
            col.child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.success.s200)
                    .bg(palette.success.s50)
                    .px_3p5()
                    .py_2()
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.success.s800)
                            .child(msg.clone()),
                    )
                    .child(
                        Button::new("auto-notice-close")
                            .small()
                            .ghost()
                            .label("닫기")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.automations_state.action_notice = None;
                                cx.notify();
                            })),
                    ),
            )
        })
        .when_some(state.action_error.as_ref(), |col, err| {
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
        })
        .child(body)
        .into_any_element()
}

fn render_routine_list(
    shell: &DesktopShell,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let state = &shell.automations_state;
    let projects = &shell.chat_state.projects;
    let stats = &state.stats;

    let cards = h_flex()
        .gap_3()
        .flex_wrap()
        .child(summary_card(
            "전체 루틴",
            if state.routines_loaded {
                stats.total.to_string()
            } else {
                "-".to_string()
            },
            None,
            palette.text_main,
            palette,
        ))
        .child(summary_card(
            "활성",
            if state.routines_loaded {
                stats.enabled.to_string()
            } else {
                "-".to_string()
            },
            None,
            palette.primary,
            palette,
        ))
        .child(summary_card(
            "실행 중",
            if state.routines_loaded {
                stats.running.to_string()
            } else {
                "-".to_string()
            },
            None,
            palette.info.s700,
            palette,
        ))
        .child(summary_card(
            "최근 24시간 실패",
            if state.routines_loaded {
                stats.recent_24h_failed.to_string()
            } else {
                "-".to_string()
            },
            state
                .routines_loaded
                .then(|| format!("완료 {}건", stats.recent_24h_completed)),
            if stats.recent_24h_failed > 0 {
                palette.danger.s700
            } else {
                palette.text_main
            },
            palette,
        ));

    let list_body: AnyElement = if let Some(err) = &state.routines_error {
        div()
            .rounded_lg()
            .border_1()
            .border_color(palette.danger.s200)
            .bg(palette.danger.s50)
            .p_4()
            .text_size(text_secondary_size())
            .text_color(palette.danger.s800)
            .child(err.clone())
            .into_any_element()
    } else if state.routines_loading && !state.routines_loaded {
        div()
            .p_6()
            .text_size(text_secondary_size())
            .text_color(palette.text_muted)
            .child("자동화 목록을 불러오는 중…")
            .into_any_element()
    } else if state.routines.is_empty() {
        v_flex()
            .items_center()
            .gap_2p5()
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .p_8()
            .child(
                div()
                    .text_size(rems(1.0))
                    .font_bold()
                    .text_color(palette.text_main)
                    .child("등록된 자동화가 아직 없어요"),
            )
            .child(
                Button::new("auto-empty-create")
                    .primary()
                    .icon(IconName::Plus)
                    .label("새 자동화 만들기")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_routine_builder(RoutineBuilderMode::Create, None, window, cx);
                    })),
            )
            .into_any_element()
    } else {
        let mut list = v_flex().gap_3();
        for r in &state.routines {
            let rid = r.id.clone();
            let rid_toggle = rid.clone();
            let rid_run = rid.clone();
            let rid_detail = rid.clone();
            let rid_del = rid.clone();
            let rid_del_confirm = rid.clone();
            let enabled = r.enabled;
            let busy = state.busy_routine_id.as_deref() == Some(r.id.as_str());
            let confirming_delete = state.confirm_delete_id.as_deref() == Some(r.id.as_str());

            let last_status = if r.running {
                Some(RoutineRunStatus::Running)
            } else {
                r.last_run.as_ref().map(|lr| lr.status).or(r.last_status)
            };
            let last_run_id = r.last_run.as_ref().map(|lr| lr.id);
            let last_run_at = r
                .last_run
                .as_ref()
                .map(|lr| lr.started_at.as_str())
                .or(r.last_run_at.as_deref());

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
                                                    "rt-title-{}",
                                                    r.id
                                                )))
                                                .cursor_pointer()
                                                .text_size(rems(0.95))
                                                .font_bold()
                                                .text_color(palette.text_main)
                                                .hover(|s| s.text_color(palette.primary))
                                                .on_click(cx.listener({
                                                    let id = rid.clone();
                                                    move |this, _, _, cx| {
                                                        this.open_routine_detail(id.clone(), cx);
                                                    }
                                                }))
                                                .child(r.name.clone()),
                                        )
                                        .child(pill_badge(
                                            if r.enabled { "활성" } else { "꺼짐" },
                                            if r.enabled {
                                                PillTone::Success
                                            } else {
                                                PillTone::Neutral
                                            },
                                            palette,
                                            None,
                                        ))
                                        .child(pill_badge(
                                            r.notify_mode.label(),
                                            tone_to_pill(r.notify_mode.tone()),
                                            palette,
                                            None,
                                        ))
                                        .when(r.running, |row| {
                                            row.child(pill_badge(
                                                "실행 중",
                                                PillTone::Info,
                                                palette,
                                                None,
                                            ))
                                        }),
                                )
                                .when(!r.description.trim().is_empty(), |col| {
                                    col.child(
                                        div()
                                            .text_size(text_secondary_size())
                                            .text_color(palette.text_muted)
                                            .child(r.description.clone()),
                                    )
                                })
                                .child(
                                    h_flex()
                                        .flex_wrap()
                                        .gap_x_4()
                                        .gap_y_1()
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_muted)
                                        .child(format!(
                                            "주기: {}",
                                            format_routine_schedule(
                                                r.schedule_kind,
                                                &r.schedule_spec,
                                                Some(&r.timezone)
                                            )
                                        ))
                                        .child(format!(
                                            "대상: {}",
                                            routine_target_label(
                                                r.project_id.as_deref(),
                                                r.repo.as_deref(),
                                                projects
                                            )
                                        ))
                                        .child(format!(
                                            "다음 실행: {}",
                                            format_next_run_ko(r.next_run_at.as_deref(), r.enabled)
                                        )),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap_2()
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_muted)
                                        .child("마지막 실행:")
                                        .when_some(last_status, |row, st| {
                                            row.child(pill_badge(
                                                st.label(),
                                                tone_to_pill(st.tone()),
                                                palette,
                                                None,
                                            ))
                                            .when_some(last_run_at, |r2, ts| {
                                                r2.child(format_relative_time(ts))
                                            })
                                            .when_some(last_run_id, |r2, run_id| {
                                                let rt_id = r.id.clone();
                                                r2.child(
                                                    Button::new(gpui_kit::SharedString::from(
                                                        format!("rt-last-run-{run_id}"),
                                                    ))
                                                    .small()
                                                    .ghost()
                                                    .label(format!("결과 #{run_id}"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.open_routine_run_detail(
                                                            rt_id.clone(),
                                                            run_id,
                                                            cx,
                                                        );
                                                    })),
                                                )
                                            })
                                        })
                                        .when(last_status.is_none(), |row| row.child("이력 없음")),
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
                                    gpui_kit::SharedString::from(format!("rt-toggle-{}", r.id)),
                                    r.enabled,
                                    busy,
                                    if r.enabled { "활성" } else { "꺼짐" },
                                    palette,
                                    cx.listener(move |this, _, _, cx| {
                                        this.toggle_routine_enabled(
                                            rid_toggle.clone(),
                                            !enabled,
                                            cx,
                                        );
                                    }),
                                ))
                                .child(
                                    Button::new(gpui_kit::SharedString::from(format!(
                                        "rt-run-{}",
                                        r.id
                                    )))
                                    .disabled(busy || r.running)
                                    .label("지금 실행")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.trigger_routine_now(rid_run.clone(), cx);
                                    })),
                                )
                                .child(
                                    Button::new(gpui_kit::SharedString::from(format!(
                                        "rt-detail-{}",
                                        r.id
                                    )))
                                    .label("상세")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_routine_detail(rid_detail.clone(), cx);
                                    })),
                                )
                                .child(if confirming_delete {
                                    h_flex()
                                        .flex_wrap()
                                        .gap_2()
                                        .child(
                                            Button::new(gpui_kit::SharedString::from(format!(
                                                "rt-del-confirm-{}",
                                                r.id
                                            )))
                                            .danger()
                                            .disabled(busy)
                                            .label("삭제 확인")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.delete_routine_by_id(
                                                    rid_del_confirm.clone(),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            Button::new(gpui_kit::SharedString::from(format!(
                                                "rt-del-cancel-{}",
                                                r.id
                                            )))
                                            .ghost()
                                            .label("취소")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.automations_state.confirm_delete_id = None;
                                                cx.notify();
                                            })),
                                        )
                                        .into_any_element()
                                } else {
                                    Button::new(gpui_kit::SharedString::from(format!(
                                        "rt-del-{}",
                                        r.id
                                    )))
                                    .small()
                                    .ghost()
                                    .icon(IconName::Delete)
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.automations_state.confirm_delete_id =
                                            Some(rid_del.clone());
                                        cx.notify();
                                    }))
                                    .into_any_element()
                                }),
                        ),
                );
            list = list.child(card);
        }
        list.into_any_element()
    };

    v_flex().gap_4().child(cards).child(list_body).into_any_element()
}

fn render_routine_detail(
    shell: &DesktopShell,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let state = &shell.automations_state;
    let projects = &shell.chat_state.projects;

    if state.detail_loading && state.detail_routine.is_none() {
        return div()
            .p_6()
            .text_size(text_secondary_size())
            .text_color(palette.text_muted)
            .child("루틴 정보를 불러오는 중…")
            .into_any_element();
    }

    let Some(routine) = state.detail_routine.as_ref() else {
        return v_flex()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .p_5()
            .child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.danger.s700)
                    .child(
                        state
                            .detail_error
                            .clone()
                            .unwrap_or_else(|| "루틴을 찾지 못했어요.".to_string()),
                    ),
            )
            .child(
                Button::new("rt-detail-back-err")
                    .label("내 자동화로 돌아가기")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_automations_list(cx);
                    })),
            )
            .into_any_element();
    };

    let busy = state.busy_routine_id.as_deref() == Some(routine.id.as_str());
    let confirming_delete = state.confirm_delete_id.as_deref() == Some(routine.id.as_str());
    let rid = routine.id.clone();
    let enabled = routine.enabled;
    let agent_text = routine
        .agent
        .as_ref()
        .map(tp_core::AgentConf::summary_label)
        .unwrap_or_else(|| "전역 설정 따름".to_string());

    let mut runs_section = v_flex().gap_2();
    if state.detail_runs.is_empty() {
        let rid_run_empty = routine.id.clone();
        runs_section = runs_section.child(
            v_flex()
                .items_center()
                .gap_2p5()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_5()
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child("실행 이력이 없어요."),
                )
                .child(
                    Button::new("rt-detail-empty-run")
                        .small()
                        .icon(IconName::Play)
                        .disabled(busy || routine.running)
                        .label("지금 실행")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.trigger_routine_now(rid_run_empty.clone(), cx);
                        })),
                ),
        );
    } else {
        for run in &state.detail_runs {
            let run_id = run.id;
            let rt_id = routine.id.clone();
            let summary = run
                .error
                .as_deref()
                .or(run.summary.as_deref())
                .unwrap_or("-");
            runs_section = runs_section.child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .px_3p5()
                    .py_2p5()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2p5()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .font_semibold()
                                    .text_color(palette.text_main)
                                    .child(format!("#{run_id}")),
                            )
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
                                    .child(run.trigger.label()),
                            )
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(format_local_dt(Some(&run.started_at))),
                            )
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(format_duration_korean(run.duration_s)),
                            )
                            .child(
                                div()
                                    .max_w(px(360.0))
                                    .truncate()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_main)
                                    .child(summary.to_string()),
                            ),
                    )
                    .child(
                        Button::new(gpui_kit::SharedString::from(format!("rt-drun-{run_id}")))
                            .small()
                            .label("상세 보기")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_routine_run_detail(rt_id.clone(), run_id, cx);
                            })),
                    ),
            );
        }
    }

    v_flex()
        .gap_4()
        .child(
            h_flex()
                .justify_between()
                .items_start()
                .flex_wrap()
                .gap_3()
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            Button::new("rt-detail-back")
                                .small()
                                .ghost()
                                .label("← 내 자동화 목록")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_automations_list(cx);
                                })),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_size(rems(1.1))
                                        .font_bold()
                                        .text_color(palette.text_main)
                                        .child(routine.name.clone()),
                                )
                                .child(pill_badge(
                                    if routine.enabled { "활성" } else { "꺼짐" },
                                    if routine.enabled {
                                        PillTone::Success
                                    } else {
                                        PillTone::Neutral
                                    },
                                    palette,
                                    None,
                                ))
                                .when(routine.running, |r| {
                                    r.child(pill_badge("실행 중", PillTone::Info, palette, None))
                                }),
                        )
                        .when(!routine.description.trim().is_empty(), |col| {
                            col.child(
                                div()
                                    .text_size(text_secondary_size())
                                    .text_color(palette.text_muted)
                                    .child(routine.description.clone()),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .max_w_full()
                        .min_w_0()
                        .child(toggle_switch_disabled(
                            "rt-detail-toggle",
                            routine.enabled,
                            busy,
                            if routine.enabled { "활성" } else { "꺼짐" },
                            palette,
                            cx.listener({
                                let id = rid.clone();
                                move |this, _, _, cx| {
                                    this.toggle_routine_enabled(id.clone(), !enabled, cx);
                                }
                            }),
                        ))
                        .child(
                            Button::new("rt-detail-run")
                                .disabled(busy || routine.running)
                                .label("지금 실행")
                                .on_click(cx.listener({
                                    let id = rid.clone();
                                    move |this, _, _, cx| {
                                        this.trigger_routine_now(id.clone(), cx);
                                    }
                                })),
                        )
                        .child(
                            Button::new("rt-detail-edit-ai")
                                .primary()
                                .label("AI와 수정하기")
                                .on_click(cx.listener({
                                    let id = rid.clone();
                                    move |this, _, window, cx| {
                                        this.open_routine_builder(
                                            RoutineBuilderMode::Edit,
                                            Some(id.clone()),
                                            window,
                                            cx,
                                        );
                                    }
                                })),
                        )
                        .child(
                            Button::new("rt-detail-edit-direct")
                                .label("직접 편집")
                                .on_click(cx.listener({
                                    let id = rid.clone();
                                    move |this, _, window, cx| {
                                        this.open_routine_builder_with_pane(
                                            RoutineBuilderMode::Edit,
                                            Some(id.clone()),
                                            RoutineBuilderPaneMode::Direct,
                                            window,
                                            cx,
                                        );
                                    }
                                })),
                        )
                        .child(if confirming_delete {
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    Button::new("rt-detail-del-confirm")
                                        .danger()
                                        .disabled(busy)
                                        .label("삭제 확인")
                                        .on_click(cx.listener({
                                            let id = rid.clone();
                                            move |this, _, _, cx| {
                                                this.delete_routine_by_id(id.clone(), cx);
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("rt-detail-del-cancel")
                                        .ghost()
                                        .label("취소")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.automations_state.confirm_delete_id = None;
                                            cx.notify();
                                        })),
                                )
                                .into_any_element()
                        } else {
                            Button::new("rt-detail-del")
                                .icon(IconName::Delete)
                                .label("삭제")
                                .disabled(busy)
                                .on_click(cx.listener({
                                    let id = rid.clone();
                                    move |this, _, _, cx| {
                                        this.automations_state.confirm_delete_id = Some(id.clone());
                                        cx.notify();
                                    }
                                }))
                                .into_any_element()
                        }),
                ),
        )
        .child(
            v_flex()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_4()
                .child(
                    div()
                        .text_size(rems(0.9))
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("설정 정보"),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_x_6()
                        .gap_y_3()
                        .child(meta_kv(
                            "실행 스케줄",
                            format_routine_schedule(
                                routine.schedule_kind,
                                &routine.schedule_spec,
                                Some(&routine.timezone),
                            ),
                            palette,
                        ))
                        .child(meta_kv("타임존", routine.timezone.clone(), palette))
                        .child(meta_kv(
                            "다음 실행",
                            format_next_run_ko(routine.next_run_at.as_deref(), routine.enabled),
                            palette,
                        ))
                        .child(meta_kv(
                            "마지막 실행",
                            format_local_dt(routine.last_run_at.as_deref()),
                            palette,
                        ))
                        .child(meta_kv(
                            "대상 프로젝트 · 레포",
                            routine_target_label(
                                routine.project_id.as_deref(),
                                routine.repo.as_deref(),
                                projects,
                            ),
                            palette,
                        ))
                        .child(meta_kv(
                            "알림 정책",
                            routine.notify_mode.label().to_string(),
                            palette,
                        ))
                        .child(meta_kv(
                            "실행 제한 시간",
                            format!("{}분", routine.timeout_min),
                            palette,
                        ))
                        .child(meta_kv("에이전트", agent_text, palette))
                        .child(meta_kv("루틴 ID", routine.id.clone(), palette)),
                ),
        )
        .child(
            v_flex()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_4()
                .child(
                    div()
                        .text_size(rems(0.9))
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("실행 프롬프트"),
                )
                .child(
                    div()
                        .rounded_md()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.grey.s50)
                        .p_3()
                        .text_size(text_badge_size())
                        .text_color(palette.text_main)
                        .child(routine.prompt.clone()),
                ),
        )
        .child(
            v_flex()
                .gap_2()
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(rems(0.95))
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("최근 실행 이력"),
                        )
                        .child(
                            Button::new("rt-detail-all-runs")
                                .small()
                                .ghost()
                                .label("전체 실행 모니터링 →")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_automations_runs(cx);
                                })),
                        ),
                )
                .child(runs_section),
        )
        .into_any_element()
}

fn meta_kv(label: &str, value: String, palette: &TpPalette) -> AnyElement {
    v_flex()
        .min_w(px(160.0))
        .gap_0p5()
        .child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(label.to_string()),
        )
        .child(
            div()
                .text_size(text_secondary_size())
                .font_medium()
                .text_color(palette.text_main)
                .child(value),
        )
        .into_any_element()
}

fn render_routine_builder(
    shell: &DesktopShell,
    mode: RoutineBuilderMode,
    routine_id: Option<&str>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let state = &shell.automations_state;
    let inputs = &shell.routine_inputs;
    let projects = &shell.chat_state.projects;
    let fields = &state.form;

    let title = match mode {
        RoutineBuilderMode::Create => "새 자동화 만들기".to_string(),
        RoutineBuilderMode::Edit => format!(
            "{} · 편집",
            state
                .detail_routine
                .as_ref()
                .map(|r| r.name.as_str())
                .or(routine_id)
                .unwrap_or("자동화")
        ),
    };

    let preview = inputs.schedule_preview(fields, cx);

    let mut repo_options: BTreeSet<String> = BTreeSet::new();
    for p in projects {
        if !fields.project_id.is_empty() && p.id != fields.project_id {
            continue;
        }
        for r in &p.repos {
            repo_options.insert(r.name.clone());
        }
    }
    if !fields.repo.trim().is_empty() {
        repo_options.insert(fields.repo.clone());
    }

    let chat_panel = if state.builder_pane_mode == RoutineBuilderPaneMode::Chat {
        let examples = match mode {
            RoutineBuilderMode::Create => BUILDER_CREATE_EXAMPLES,
            RoutineBuilderMode::Edit => BUILDER_EDIT_EXAMPLES,
        };
        let is_busy = state.is_builder_busy();

        let mut msg_list = v_flex().gap_2p5();
        if state.builder_messages.is_empty() {
            let mut chips = h_flex().flex_wrap().gap_2();
            for (idx, ex) in examples.iter().enumerate() {
                let text = (*ex).to_string();
                chips = chips.child(
                    Button::new(gpui_kit::SharedString::from(format!("rb-ex-{idx}")))
                        .small()
                        .disabled(is_busy)
                        .label(text.clone())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.send_routine_builder_message_text(text.clone(), window, cx);
                        })),
                );
            }
            msg_list = msg_list
                .child(
                    div()
                        .text_size(text_badge_size())
                        .font_semibold()
                        .text_color(palette.text_muted)
                        .child("예시로 시작"),
                )
                .child(chips);
        } else {
            for msg in &state.builder_messages {
                let is_user = msg.role == "user";
                let raw_text = msg.text.as_deref().unwrap_or("");
                let (display_text, drafts) = if is_user {
                    (raw_text.to_string(), Vec::new())
                } else {
                    strip_routine_draft_fences(raw_text)
                };
                let bubble = v_flex()
                    .gap_1p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(if is_user {
                        palette.primary_scale.s200
                    } else {
                        palette.border
                    })
                    .bg(if is_user {
                        palette.primary_scale.s50
                    } else {
                        palette.grey.s50
                    })
                    .p_3()
                    .child(
                        div()
                            .text_size(text_badge_size())
                            .font_semibold()
                            .text_color(if is_user {
                                palette.primary
                            } else {
                                palette.text_muted
                            })
                            .child(if is_user { "나" } else { "AI 빌더" }),
                    )
                    .when(!display_text.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_main)
                                .child(display_text),
                        )
                    })
                    .when(!drafts.is_empty(), |col| {
                        let last_draft = drafts.last().cloned().unwrap();
                        let summary = format_routine_schedule(
                            last_draft.schedule_kind,
                            &last_draft.schedule_spec,
                            Some(&last_draft.timezone),
                        );
                        col.child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .rounded_md()
                                .border_1()
                                .border_color(palette.info.s200)
                                .bg(palette.info.s50)
                                .px_2p5()
                                .py_1p5()
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .text_color(palette.info.s800)
                                        .child(format!("초안 제안: {} · {}", last_draft.name, summary)),
                                )
                                .child(
                                    Button::new(gpui_kit::SharedString::from(format!(
                                        "rb-apply-msg-{}",
                                        msg.id
                                    )))
                                    .label("초안에 반영")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.apply_builder_draft_to_form(&last_draft, window, cx);
                                    })),
                                ),
                        )
                    });
                msg_list = msg_list.child(bubble);
            }
        }

        Some(
            v_flex()
                .flex_1()
                .min_w(px(320.0))
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_4()
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(rems(0.95))
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("AI 빌더 대화"),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .when(is_busy, |row| {
                                    row.child(pill_badge("작성 중…", PillTone::Info, palette, None))
                                        .child(
                                            Button::new("rb-stop-btn")
                                                .danger()
                                                .disabled(state.builder_stopping)
                                                .label("중지")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.stop_routine_builder_chat(cx);
                                                })),
                                        )
                                })
                                .when(state.builder_chat_id.is_some(), |row| {
                                    row.child(
                                        Button::new("rb-reset-btn")
                                            .small()
                                            .ghost()
                                            .disabled(is_busy)
                                            .label("새 대화")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.reset_routine_builder_chat(window, cx);
                                            })),
                                    )
                                }),
                        ),
                )
                .child(msg_list)
                .when_some(
                    state
                        .builder_busy
                        .as_ref()
                        .filter(|b| !b.log.trim().is_empty()),
                    |col, busy| {
                        col.child(
                            div()
                                .rounded_md()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.grey.s50)
                                .p_2p5()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(busy.log.clone()),
                        )
                    },
                )
                .when_some(state.builder_error.as_ref(), |col, err| {
                    col.child(
                        div()
                            .text_size(text_badge_size())
                            .text_color(palette.danger.s700)
                            .child(err.clone()),
                    )
                })
                .child(
                    v_flex()
                        .gap_2()
                        .child(Textarea::new(&inputs.builder_chat).h(px(80.0)))
                        .child(
                            h_flex().justify_end().child(
                                Button::new("rb-send-btn")
                                    .primary()
                                    .disabled(is_busy)
                                    .label("전송")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let text = this
                                            .routine_inputs
                                            .builder_chat
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if !text.is_empty() {
                                            this.send_routine_builder_message_text(
                                                text, window, cx,
                                            );
                                        }
                                    })),
                            ),
                        ),
                )
                .into_any_element(),
        )
    } else {
        None
    };

    // Schedule editor section
    let mut kind_row = h_flex().gap_2().flex_wrap();
    for kind in RoutineScheduleKind::ALL {
        kind_row = kind_row.child(
            Button::new(gpui_kit::SharedString::from(format!(
                "rf-kind-{}",
                kind.as_str()
            )))
            .small()
            .when(fields.schedule_kind == kind, |b| b.primary())
            .label(kind.label())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.automations_state.form.schedule_kind = kind;
                cx.notify();
            })),
        );
    }

    let schedule_detail_controls: AnyElement = match fields.schedule_kind {
        RoutineScheduleKind::Interval => h_flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(div().w(px(100.0)).child(Input::new(&inputs.interval)))
            .child(
                Button::new("rf-unit-min")
                    .small()
                    .when(!fields.interval_unit_hour, |b| b.primary())
                    .label("분")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.automations_state.form.interval_unit_hour = false;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("rf-unit-hour")
                    .small()
                    .when(fields.interval_unit_hour, |b| b.primary())
                    .label("시간")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.automations_state.form.interval_unit_hour = true;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("rf-preset-15m")
                    .small()
                    .label("15분")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.automations_state.form.interval_unit_hour = false;
                        this.routine_inputs
                            .interval
                            .update(cx, |s, cx| s.set_value("15", window, cx));
                        cx.notify();
                    })),
            )
            .child(
                Button::new("rf-preset-1h")
                    .small()
                    .label("1시간")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.automations_state.form.interval_unit_hour = true;
                        this.routine_inputs
                            .interval
                            .update(cx, |s, cx| s.set_value("1", window, cx));
                        cx.notify();
                    })),
            )
            .child(
                Button::new("rf-preset-6h")
                    .small()
                    .label("6시간")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.automations_state.form.interval_unit_hour = true;
                        this.routine_inputs
                            .interval
                            .update(cx, |s, cx| s.set_value("6", window, cx));
                        cx.notify();
                    })),
            )
            .into_any_element(),
        RoutineScheduleKind::Daily => h_flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child("실행 시각 (HH:MM)"),
            )
            .child(div().w(px(120.0)).child(Input::new(&inputs.time)))
            .into_any_element(),
        RoutineScheduleKind::Weekly => {
            let mut days_row = h_flex().gap_1p5().flex_wrap();
            for (idx, lbl) in WEEKDAY_LABELS.iter().enumerate() {
                let day = idx as u8;
                let selected = fields.days.contains(&day);
                days_row = days_row.child(
                    Button::new(gpui_kit::SharedString::from(format!("rf-day-{day}")))
                        .small()
                        .when(selected, |b| b.primary())
                        .label(*lbl)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let days = &mut this.automations_state.form.days;
                            if days.contains(&day) {
                                if days.len() > 1 {
                                    days.retain(|d| *d != day);
                                }
                            } else {
                                days.push(day);
                                days.sort_unstable();
                            }
                            cx.notify();
                        })),
                );
            }
            v_flex()
                .gap_2()
                .child(days_row)
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child("실행 시각 (HH:MM)"),
                        )
                        .child(div().w(px(120.0)).child(Input::new(&inputs.time))),
                )
                .into_any_element()
        }
        RoutineScheduleKind::Cron => {
            let normalized_cron = inputs.cron_parts(cx).join(" ");

            let mut preset_row = h_flex().gap_1p5().flex_wrap();
            for (idx, (label, expr)) in CRON_PRESETS.iter().enumerate() {
                let expr_owned = (*expr).to_string();
                let active = normalized_cron == *expr;
                preset_row = preset_row.child(
                    Button::new(gpui_kit::SharedString::from(format!(
                        "rf-cron-preset-{idx}"
                    )))
                    .small()
                    .when(active, |b| b.primary())
                    .label(*label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.routine_inputs.set_cron_expr(&expr_owned, window, cx);
                        cx.notify();
                    })),
                );
            }

            let cron_fields_meta: [(&str, &str, &Entity<InputState>); 5] = [
                ("분", "0-59", &inputs.cron_min),
                ("시", "0-23", &inputs.cron_hour),
                ("일", "1-31", &inputs.cron_dom),
                ("월", "1-12", &inputs.cron_mon),
                ("요일", "0=일..6=토", &inputs.cron_dow),
            ];
            let mut fields_row = h_flex().gap_2().flex_wrap();
            for (lbl, range, ent) in cron_fields_meta {
                fields_row = fields_row.child(
                    v_flex()
                        .flex_1()
                        .min_w(px(76.0))
                        .gap_1()
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child(lbl),
                                )
                                .child(
                                    div()
                                        .text_size(rems(0.6875))
                                        .text_color(palette.text_muted)
                                        .child(range),
                                ),
                        )
                        .child(Input::new(ent)),
                );
            }

            v_flex()
                .gap_2()
                .child(preset_row)
                .child(fields_row)
                .into_any_element()
        }
    };

    // Project selector chips
    let mut proj_row = h_flex().flex_wrap().gap_2().child(
        Button::new("rf-proj-none")
            .small()
            .when(fields.project_id.is_empty(), |b| b.primary())
            .label("공용 작업공간")
            .on_click(cx.listener(|this, _, _, cx| {
                this.automations_state.form.project_id.clear();
                cx.notify();
            })),
    );
    for p in projects {
        let pid = p.id.clone();
        let selected = fields.project_id == p.id;
        proj_row = proj_row.child(
            Button::new(gpui_kit::SharedString::from(format!("rf-proj-{}", p.id)))
                .small()
                .when(selected, |b| b.primary())
                .label(p.name.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.automations_state.form.project_id = pid.clone();
                    if !this.automations_state.form.repo.is_empty() {
                        let valid_repo = this
                            .chat_state
                            .projects
                            .iter()
                            .find(|pr| pr.id == pid)
                            .is_some_and(|pr| {
                                pr.repos
                                    .iter()
                                    .any(|r| r.name == this.automations_state.form.repo)
                            });
                        if !valid_repo {
                            this.automations_state.form.repo.clear();
                        }
                    }
                    cx.notify();
                })),
        );
    }

    // Repo selector chips
    let mut repo_row = h_flex().flex_wrap().gap_2().child(
        Button::new("rf-repo-none")
            .small()
            .when(fields.repo.is_empty(), |b| b.primary())
            .label("지정 안 함")
            .on_click(cx.listener(|this, _, _, cx| {
                this.automations_state.form.repo.clear();
                cx.notify();
            })),
    );
    for (idx, repo_name) in repo_options.iter().enumerate() {
        let rname = repo_name.clone();
        let selected = fields.repo == *repo_name;
        repo_row = repo_row.child(
            Button::new(gpui_kit::SharedString::from(format!("rf-repo-{idx}")))
                .small()
                .when(selected, |b| b.primary())
                .label(repo_name.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.automations_state.form.repo = rname.clone();
                    cx.notify();
                })),
        );
    }

    // Notify mode selector
    let mut notify_row = h_flex().flex_wrap().gap_2();
    for nm in RoutineNotifyMode::ALL {
        notify_row = notify_row.child(
            Button::new(gpui_kit::SharedString::from(format!(
                "rf-notify-{}",
                nm.as_str()
            )))
            .small()
            .when(fields.notify_mode == nm, |b| b.primary())
            .label(nm.label())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.automations_state.form.notify_mode = nm;
                cx.notify();
            })),
        );
    }

    let form_panel = v_flex()
        .flex_1()
        .min_w(px(380.0))
        .gap_3p5()
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_4()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_size(rems(0.95))
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("자동화 설정 초안"),
                )
                .child(toggle_switch(
                    "rf-enabled-toggle",
                    fields.enabled,
                    if fields.enabled { "활성" } else { "꺼짐" },
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.automations_state.form.enabled = !this.automations_state.form.enabled;
                        cx.notify();
                    }),
                )),
        )
        .when_some(state.builder_notice.as_ref(), |col, msg| {
            col.child(
                div()
                    .rounded_md()
                    .border_1()
                    .border_color(palette.info.s200)
                    .bg(palette.info.s50)
                    .px_3()
                    .py_1p5()
                    .text_size(text_badge_size())
                    .text_color(palette.info.s800)
                    .child(msg.clone()),
            )
        })
        .child(
            v_flex()
                .gap_1()
                .child(field_label("이름 *", palette))
                .child(Input::new(&inputs.name)),
        )
        .child(
            v_flex()
                .gap_1()
                .child(field_label("설명", palette))
                .child(Input::new(&inputs.description)),
        )
        .child(
            v_flex()
                .gap_2p5()
                .rounded_md()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .p_3()
                .child(field_label("실행 스케줄", palette))
                .child(kind_row)
                .child(schedule_detail_controls)
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child("타임존"),
                        )
                        .child(div().w(px(150.0)).child(Input::new(&inputs.timezone)))
                        .child(
                            Button::new("rf-tz-seoul")
                                .small()
                                .label("서울")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.routine_inputs
                                        .timezone
                                        .update(cx, |s, cx| s.set_value("Asia/Seoul", window, cx));
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("rf-tz-utc")
                                .small()
                                .label("UTC")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.routine_inputs
                                        .timezone
                                        .update(cx, |s, cx| s.set_value("UTC", window, cx));
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child("제한 시간(분)"),
                        )
                        .child(div().w(px(72.0)).child(Input::new(&inputs.timeout))),
                )
                .child(if fields.schedule_kind == RoutineScheduleKind::Cron {
                    let tz_val = inputs.timezone.read(cx).value().to_string();
                    let cron_preview = inputs
                        .validate_cron_inputs(cx)
                        .and_then(|norm| preview_cron_next_run(&norm, &tz_val, Utc::now()));
                    match cron_preview {
                        Ok(p) => h_flex()
                            .justify_between()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .rounded_md()
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.surface)
                            .px_2p5()
                            .py_1p5()
                            .child(
                                h_flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .child(pill_badge("다음 실행", PillTone::Info, palette, None))
                                    .child(
                                        div()
                                            .text_size(text_badge_size())
                                            .font_semibold()
                                            .text_color(palette.text_main)
                                            .child(p.next_run_label),
                                    )
                                    .when_some(p.relative_label, |row, rel| {
                                        row.child(
                                            div()
                                                .text_size(text_badge_size())
                                                .text_color(palette.text_muted)
                                                .child(format!("({rel})")),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .when_some(p.description, |row, desc| {
                                        row.child(
                                            div()
                                                .text_size(text_badge_size())
                                                .font_semibold()
                                                .text_color(palette.primary)
                                                .child(desc),
                                        )
                                    })
                                    .child(pill_badge(p.normalized, PillTone::Neutral, palette, None)),
                            )
                            .into_any_element(),
                        Err(err) => div()
                            .rounded_md()
                            .border_1()
                            .border_color(palette.danger.s200)
                            .bg(palette.danger.s50)
                            .px_2p5()
                            .py_1p5()
                            .text_size(text_badge_size())
                            .text_color(palette.danger.s700)
                            .child(err)
                            .into_any_element(),
                    }
                } else {
                    match preview {
                        Ok(summary) => h_flex()
                            .items_center()
                            .gap_2()
                            .rounded_md()
                            .bg(palette.primary_scale.s50)
                            .px_2p5()
                            .py_1p5()
                            .child(pill_badge("미리보기", PillTone::Primary, palette, None))
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .font_semibold()
                                    .text_color(palette.text_main)
                                    .child(summary),
                            )
                            .into_any_element(),
                        Err(err) => div()
                            .text_size(text_badge_size())
                            .text_color(palette.danger.s700)
                            .child(err)
                            .into_any_element(),
                    }
                }),
        )
        .child(
            v_flex()
                .gap_1()
                .child(field_label("대상 프로젝트", palette))
                .child(proj_row),
        )
        .child(
            v_flex()
                .gap_1()
                .child(field_label("대상 레포", palette))
                .child(repo_row),
        )
        .child(
            v_flex()
                .gap_1()
                .child(field_label("알림 정책", palette))
                .child(notify_row)
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(fields.notify_mode.description()),
                ),
        )
        .child(
            v_flex()
                .gap_1()
                .child(field_label("실행 프롬프트 *", palette))
                .child(Textarea::new(&inputs.prompt).h(px(140.0))),
        )
        .when_some(
            state
                .builder_validation_error
                .as_ref()
                .or(state.builder_save_error.as_ref()),
            |col, err| {
                col.child(
                    div()
                        .rounded_md()
                        .border_1()
                        .border_color(palette.danger.s200)
                        .bg(palette.danger.s50)
                        .px_3()
                        .py_2()
                        .text_size(text_badge_size())
                        .text_color(palette.danger.s800)
                        .child(err.clone()),
                )
            },
        )
        .child(
            h_flex()
                .flex_wrap()
                .justify_end()
                .gap_2()
                .pt_2()
                .border_t_1()
                .border_color(palette.border)
                .child(
                    Button::new("rf-cancel-btn")
                        .disabled(state.builder_saving)
                        .label("취소")
                        .on_click(cx.listener({
                            let back_id = routine_id.map(str::to_string);
                            move |this, _, _, cx| {
                                if let Some(id) = back_id.clone() {
                                    this.open_routine_detail(id, cx);
                                } else {
                                    this.open_automations_list(cx);
                                }
                            }
                        })),
                )
                .child(
                    Button::new("rf-save-btn")
                        .disabled(state.builder_saving)
                        .label("저장")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.submit_routine_builder_save(false, cx);
                        })),
                )
                .child(
                    Button::new("rf-save-run-btn")
                        .primary()
                        .disabled(state.builder_saving)
                        .label("저장 후 바로 실행")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.submit_routine_builder_save(true, cx);
                        })),
                ),
        );

    v_flex()
        .gap_4()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .flex_wrap()
                .gap_3()
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            Button::new("rb-back-btn")
                                .small()
                                .ghost()
                                .label(if mode == RoutineBuilderMode::Edit {
                                    "← 루틴 상세로 돌아가기"
                                } else {
                                    "← 내 자동화 목록"
                                })
                                .on_click(cx.listener({
                                    let back_id = routine_id.map(str::to_string);
                                    move |this, _, _, cx| {
                                        if let Some(id) = back_id.clone() {
                                            this.open_routine_detail(id, cx);
                                        } else {
                                            this.open_automations_list(cx);
                                        }
                                    }
                                })),
                        )
                        .child(
                            div()
                                .text_size(rems(1.05))
                                .font_bold()
                                .text_color(palette.text_main)
                                .child(title),
                        ),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("rb-mode-chat")
                                .when(
                                    state.builder_pane_mode == RoutineBuilderPaneMode::Chat,
                                    |b| b.primary(),
                                )
                                .label("AI와 대화")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.automations_state.builder_pane_mode =
                                        RoutineBuilderPaneMode::Chat;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("rb-mode-direct")
                                .when(
                                    state.builder_pane_mode == RoutineBuilderPaneMode::Direct,
                                    |b| b.primary(),
                                )
                                .label("직접 입력")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.automations_state.builder_pane_mode =
                                        RoutineBuilderPaneMode::Direct;
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(
            h_flex()
                .items_start()
                .flex_wrap()
                .gap_4()
                .when_some(chat_panel, |row, panel| row.child(panel))
                .child(form_panel),
        )
        .into_any_element()
}

fn field_label(label: &str, palette: &TpPalette) -> AnyElement {
    div()
        .text_size(text_badge_size())
        .font_semibold()
        .text_color(palette.text_main)
        .child(label.to_string())
        .into_any_element()
}

fn render_routine_runs(
    shell: &DesktopShell,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let state = &shell.automations_state;

    let mut routine_chips = h_flex().flex_wrap().gap_2().child(
        Button::new("runs-filter-rt-all")
            .small()
            .when(state.runs_filter_routine_id.is_empty(), |b| b.primary())
            .label("전체 루틴")
            .on_click(cx.listener(|this, _, _, cx| {
                this.automations_state.runs_filter_routine_id.clear();
                this.automations_state.runs_offset = 0;
                this.fetch_routine_runs_list(cx);
            })),
    );
    for r in &state.routines {
        let rid = r.id.clone();
        let selected = state.runs_filter_routine_id == r.id;
        routine_chips = routine_chips.child(
            Button::new(gpui_kit::SharedString::from(format!(
                "runs-filter-rt-{}",
                r.id
            )))
            .small()
            .when(selected, |b| b.primary())
            .label(r.name.clone())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.automations_state.runs_filter_routine_id = rid.clone();
                this.automations_state.runs_offset = 0;
                this.fetch_routine_runs_list(cx);
            })),
        );
    }

    let mut status_chips = h_flex().flex_wrap().gap_2().child(
        Button::new("runs-filter-st-all")
            .small()
            .when(state.runs_filter_status.is_none(), |b| b.primary())
            .label("전체")
            .on_click(cx.listener(|this, _, _, cx| {
                this.automations_state.runs_filter_status = None;
                this.automations_state.runs_offset = 0;
                this.fetch_routine_runs_list(cx);
            })),
    );
    for st in RoutineRunStatus::ALL {
        let selected = state.runs_filter_status == Some(st);
        status_chips = status_chips.child(
            Button::new(gpui_kit::SharedString::from(format!(
                "runs-filter-st-{}",
                st.as_str()
            )))
            .small()
            .when(selected, |b| b.primary())
            .label(st.label())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.automations_state.runs_filter_status = Some(st);
                this.automations_state.runs_offset = 0;
                this.fetch_routine_runs_list(cx);
            })),
        );
    }

    let list: AnyElement = if let Some(err) = &state.runs_error {
        div()
            .rounded_lg()
            .border_1()
            .border_color(palette.danger.s200)
            .bg(palette.danger.s50)
            .p_4()
            .text_size(text_secondary_size())
            .text_color(palette.danger.s800)
            .child(err.clone())
            .into_any_element()
    } else if state.runs_loading && state.runs.is_empty() {
        div()
            .p_6()
            .text_size(text_secondary_size())
            .text_color(palette.text_muted)
            .child("실행 이력을 불러오는 중…")
            .into_any_element()
    } else if state.runs.is_empty() {
        div()
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .p_6()
            .text_size(text_secondary_size())
            .text_color(palette.text_muted)
            .child("조건에 맞는 실행 기록이 없어요.")
            .into_any_element()
    } else {
        let mut rows = v_flex().gap_2();
        for run in &state.runs {
            let run_id = run.id;
            let rt_id = run.routine_id.clone();
            let rt_name = run
                .routine_name
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| run.routine_id.clone());
            let summary = run
                .error
                .as_deref()
                .or(run.summary.as_deref())
                .unwrap_or("-");
            rows = rows.child(
                h_flex()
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
                        h_flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2p5()
                            .child(
                                div()
                                    .text_size(text_secondary_size())
                                    .font_semibold()
                                    .text_color(palette.text_main)
                                    .child(format!("{rt_name} #{run_id}")),
                            )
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
                                    .child(run.trigger.label()),
                            )
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(format_local_dt(Some(&run.started_at))),
                            )
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(format_duration_korean(run.duration_s)),
                            )
                            .child(
                                div()
                                    .max_w(px(340.0))
                                    .truncate()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_main)
                                    .child(summary.to_string()),
                            ),
                    )
                    .child(
                        Button::new(gpui_kit::SharedString::from(format!("runs-open-{run_id}")))
                            .small()
                            .label("상세 보기")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_routine_run_detail(rt_id.clone(), run_id, cx);
                            })),
                    ),
            );
        }

        let offset = state.runs_offset as usize;
        let limit = ROUTINE_RUNS_PAGE_LIMIT as usize;
        let total = state.runs_total;
        v_flex()
            .gap_3()
            .child(rows)
            .when(total > limit, |col| {
                col.child(
                    h_flex()
                        .justify_end()
                        .items_center()
                        .gap_2()
                        .child(
                            Button::new("runs-prev-page")
                                .small()
                                .disabled(state.runs_offset == 0)
                                .label("이전")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.automations_state.runs_offset = this
                                        .automations_state
                                        .runs_offset
                                        .saturating_sub(ROUTINE_RUNS_PAGE_LIMIT);
                                    this.fetch_routine_runs_list(cx);
                                })),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(format!(
                                    "{}–{} / {total}",
                                    offset + 1,
                                    (offset + limit).min(total)
                                )),
                        )
                        .child(
                            Button::new("runs-next-page")
                                .small()
                                .disabled(offset + limit >= total)
                                .label("다음")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.automations_state.runs_offset += ROUTINE_RUNS_PAGE_LIMIT;
                                    this.fetch_routine_runs_list(cx);
                                })),
                        ),
                )
            })
            .into_any_element()
    };

    v_flex()
        .gap_3()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(status_chips)
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(format!("총 {}건", state.runs_total)),
                ),
        )
        .when(!state.routines.is_empty(), |col| col.child(routine_chips))
        .child(list)
        .into_any_element()
}

fn render_routine_run_detail(
    shell: &DesktopShell,
    routine_id: &str,
    run_id: i64,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let state = &shell.automations_state;
    if state.run_detail_loading && state.run_detail.is_none() {
        return div()
            .p_6()
            .text_size(text_secondary_size())
            .text_color(palette.text_muted)
            .child("실행 결과를 불러오는 중…")
            .into_any_element();
    }

    let Some(detail) = state.run_detail.as_ref() else {
        return v_flex()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .p_5()
            .child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.danger.s700)
                    .child(
                        state
                            .run_detail_error
                            .clone()
                            .unwrap_or_else(|| format!("실행 #{run_id} 기록을 찾지 못했어요.")),
                    ),
            )
            .child(
                Button::new("rr-back-err")
                    .label("실행 모니터링으로 돌아가기")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_automations_runs(cx);
                    })),
            )
            .into_any_element();
    };

    let run = &detail.run;
    let routine = &detail.routine;
    let log_tail = &detail.log_tail;
    let running = run.status == RoutineRunStatus::Running;
    let rt_id = if routine.id.is_empty() {
        routine_id.to_string()
    } else {
        routine.id.clone()
    };
    let notify_text = if running {
        format!("대기 중 ({})", routine.notify_mode.label())
    } else if run.notify_skipped {
        format!("생략됨 ({})", routine.notify_mode.label())
    } else {
        format!("발송됨 ({})", routine.notify_mode.label())
    };
    let tokens_text = run
        .tokens
        .as_ref()
        .and_then(|t| t.total)
        .map(|tot| format!("{tot} tokens"))
        .unwrap_or_else(|| "-".to_string());

    v_flex()
        .gap_4()
        .child(
            h_flex()
                .justify_between()
                .items_start()
                .flex_wrap()
                .gap_3()
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    Button::new("rr-back-routine")
                                        .small()
                                        .ghost()
                                        .label(format!("← {}", routine.name))
                                        .on_click(cx.listener({
                                            let id = rt_id.clone();
                                            move |this, _, _, cx| {
                                                this.open_routine_detail(id.clone(), cx);
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("rr-back-runs")
                                        .small()
                                        .ghost()
                                        .label("실행 모니터링")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_automations_runs(cx);
                                        })),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(rems(1.1))
                                        .font_bold()
                                        .text_color(palette.text_main)
                                        .child(format!("실행 #{}", run.id)),
                                )
                                .child(pill_badge(
                                    run.status.label(),
                                    tone_to_pill(run.status.tone()),
                                    palette,
                                    None,
                                ))
                                .child(pill_badge(
                                    run.trigger.label(),
                                    PillTone::Neutral,
                                    palette,
                                    None,
                                )),
                        )
                        .when_some(run.summary.as_ref().filter(|s| !s.trim().is_empty()), |col, s| {
                            col.child(
                                div()
                                    .text_size(text_secondary_size())
                                    .text_color(palette.text_muted)
                                    .child(s.clone()),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .when(running, |row| {
                            let id = run.id;
                            row.child(
                                Button::new("rr-stop-btn")
                                    .danger()
                                    .disabled(state.run_stopping)
                                    .label("실행 중지")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.stop_active_routine_run(id, cx);
                                    })),
                            )
                        }),
                ),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_x_6()
                .gap_y_3()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_4()
                .child(meta_kv(
                    "시작 시각",
                    format_local_dt(Some(&run.started_at)),
                    palette,
                ))
                .child(meta_kv(
                    "종료 시각",
                    if running {
                        "진행 중".to_string()
                    } else {
                        format_local_dt(run.finished_at.as_deref())
                    },
                    palette,
                ))
                .child(meta_kv(
                    "소요 시간",
                    format_duration_korean(run.duration_s),
                    palette,
                ))
                .child(meta_kv(
                    "종료 코드",
                    run.exit_code
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                    palette,
                ))
                .child(meta_kv("토큰 사용량", tokens_text, palette))
                .child(meta_kv("알림", notify_text, palette)),
        )
        .when_some(run.error.as_ref().filter(|e| !e.trim().is_empty()), |col, err| {
            col.child(
                v_flex()
                    .gap_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.danger.s200)
                    .bg(palette.danger.s50)
                    .p_4()
                    .child(
                        div()
                            .text_size(text_badge_size())
                            .font_bold()
                            .text_color(palette.danger.s800)
                            .child("오류"),
                    )
                    .child(
                        div()
                            .text_size(text_badge_size())
                            .text_color(palette.danger.s800)
                            .child(err.clone()),
                    ),
            )
        })
        .child(
            v_flex()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_4()
                .child(
                    div()
                        .text_size(rems(0.95))
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("에이전트 출력"),
                )
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(if run.output.as_deref().unwrap_or("").is_empty() {
                            palette.text_muted
                        } else {
                            palette.text_main
                        })
                        .child(
                            run.output
                                .as_deref()
                                .filter(|s| !s.trim().is_empty())
                                .map(str::to_string)
                                .unwrap_or_else(|| {
                                    if running {
                                        "에이전트가 작업 중이에요. 완료되면 최종 출력이 여기에 표시됩니다."
                                            .to_string()
                                    } else {
                                        "저장된 출력이 없어요.".to_string()
                                    }
                                }),
                        ),
                ),
        )
        .child(
            v_flex()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_4()
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new("rr-toggle-log")
                                        .small()
                                        .ghost()
                                        .icon(if state.run_log_open {
                                            IconName::ChevronDown
                                        } else {
                                            IconName::ChevronRight
                                        })
                                        .label("원본 실행 로그")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.automations_state.run_log_open =
                                                !this.automations_state.run_log_open;
                                            cx.notify();
                                        })),
                                )
                                .when(log_tail.truncated, |r| {
                                    r.child(pill_badge(
                                        "마지막 일부 표시",
                                        PillTone::Warning,
                                        palette,
                                        None,
                                    ))
                                }),
                        )
                        .when_some(log_tail.log_path.as_ref(), |r, path| {
                            r.child(
                                div()
                                    .max_w(px(320.0))
                                    .truncate()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(path.clone()),
                            )
                        }),
                )
                .when(state.run_log_open, |col| {
                    if log_tail.stdout.is_empty() && log_tail.stderr.is_empty() {
                        col.child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child("기록된 원본 로그가 없어요."),
                        )
                    } else {
                        col.when(!log_tail.stdout.is_empty(), |c| {
                            c.child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(text_badge_size())
                                            .font_semibold()
                                            .text_color(palette.text_muted)
                                            .child(if log_tail.stdout_truncated {
                                                "stdout (일부 잘림)"
                                            } else {
                                                "stdout"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .rounded_md()
                                            .border_1()
                                            .border_color(palette.border)
                                            .bg(palette.grey.s50)
                                            .p_3()
                                            .text_size(text_badge_size())
                                            .text_color(palette.text_main)
                                            .child(log_tail.stdout.clone()),
                                    ),
                            )
                        })
                        .when(!log_tail.stderr.is_empty(), |c| {
                            c.child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(text_badge_size())
                                            .font_semibold()
                                            .text_color(palette.danger.s700)
                                            .child(if log_tail.stderr_truncated {
                                                "stderr (일부 잘림)"
                                            } else {
                                                "stderr"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .rounded_md()
                                            .border_1()
                                            .border_color(palette.danger.s200)
                                            .bg(palette.danger.s50)
                                            .p_3()
                                            .text_size(text_badge_size())
                                            .text_color(palette.danger.s800)
                                            .child(log_tail.stderr.clone()),
                                    ),
                            )
                        })
                    }
                }),
        )
        .into_any_element()
}
