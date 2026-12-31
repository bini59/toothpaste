use crate::board_view::tone_to_pill;
use crate::context_menu::{
    ReleaseDeployMenuAction, ReleaseRowMenuContext, build_release_row_menu_items,
};
use crate::shell::DesktopShell;
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{
    HorizontalScrollRow, PillTone, format_relative_time, pill_badge, server_color_badge,
    text_badge_size, text_secondary_size, toggle_switch_disabled,
};
use chrono::{DateTime, Local};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    Disableable as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, rems,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use tp_core::{
    DashboardState, DeployRequest, DeployRule, DiffItem, PullRequest, Release, ServerProfile,
    StagingDiff, StagingDiffVerdict, Ticket, VersionBump, build_release_candidates, bump_tone,
    diff_verdict_meta,
    is_live_release, live_release_of, note_level_meta, parse_deploy_rules, parse_diff_items,
    parse_release_prs, pending_diff_items, preview_next_version,
    release_at_from_state, release_bump, release_status_meta, stage_meta,
};

const DIFF_COL_REPO_REMS: f32 = 8.0;
const DIFF_COL_STATUS_REMS: f32 = 10.5;
const DIFF_COL_SUMMARY_MIN_REMS: f32 = 16.0;
const DIFF_COL_DETAIL_REMS: f32 = 11.5;
const DIFF_COL_DEPLOY_REMS: f32 = 11.0;
const DIFF_ROW_GAP_REMS: f32 = 0.75; // gap_3()
const DIFF_ROW_PX_REMS: f32 = 0.875; // px_3p5()
const DIFF_TABLE_MIN_WIDTH_REMS: f32 = DIFF_COL_REPO_REMS
    + DIFF_COL_STATUS_REMS
    + DIFF_COL_SUMMARY_MIN_REMS
    + DIFF_COL_DETAIL_REMS
    + DIFF_COL_DEPLOY_REMS
    + DIFF_ROW_GAP_REMS * 4.0
    + DIFF_ROW_PX_REMS * 2.0;

const MODE_HELP: &[(&str, &str)] = &[
    (
        "staging",
        "리뷰 끝난 PR을 staging(테스트 서버)에 머지. staging 브랜치가 없고 preview_label이 있는 저장소는 프리뷰 슬롯",
    ),
    ("direct", "staging을 건너뛰고 티켓을 바로 프로덕션으로"),
    (
        "promote",
        "이미 staging에 있는 PR 하나를 프로덕션으로 (커밋 cherry-pick)",
    ),
    ("all", "staging에 쌓인 것 전체를 프로덕션으로"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseConfirmAction {
    All {
        repo: String,
        source: &'static str,
        bump: VersionBump,
    },
    TicketStaging {
        ticket_gid: String,
        pr_url: String,
    },
    TicketDirect {
        ticket_gid: String,
        pr_url: String,
        bump: VersionBump,
    },
    TicketPromote {
        ticket_gid: String,
        pr_url: String,
        bump: VersionBump,
    },
    CancelDeploy(i64),
    ToggleHold(bool),
}

#[derive(Debug, Clone, Default)]
pub struct ReleaseViewState {
    pub confirm_action: Option<ReleaseConfirmAction>,
    pub busy: bool,
    pub action_error: Option<String>,
    pub action_notice: Option<String>,
    pub expanded_diff_notes: HashSet<String>,
    pub expanded_diff_items: HashSet<String>,
    pub expanded_diff_hotfixes: HashSet<String>,
}

impl ReleaseViewState {
    pub fn reset_for_profile_switch(&mut self) {
        self.confirm_action = None;
        self.busy = false;
        self.action_error = None;
        self.action_notice = None;
        self.expanded_diff_notes.clear();
        self.expanded_diff_items.clear();
        self.expanded_diff_hotfixes.clear();
    }

    pub fn is_note_expanded(&self, repo: &str) -> bool {
        self.expanded_diff_notes.contains(repo)
    }

    pub fn toggle_note(&mut self, repo: &str) {
        if !self.expanded_diff_notes.remove(repo) {
            self.expanded_diff_notes.insert(repo.to_string());
        }
    }

    pub fn toggle_items(&mut self, repo: &str) {
        if !self.expanded_diff_items.remove(repo) {
            self.expanded_diff_items.insert(repo.to_string());
        }
    }

    pub fn toggle_hotfixes(&mut self, repo: &str) {
        if !self.expanded_diff_hotfixes.remove(repo) {
            self.expanded_diff_hotfixes.insert(repo.to_string());
        }
    }
}

fn pipeline_pill_tone(pipeline: &str) -> PillTone {
    match pipeline.to_ascii_lowercase().as_str() {
        "green" | "success" | "passed" => PillTone::Success,
        "red" | "failed" | "error" | "broken" => PillTone::Danger,
        "running" | "pending" | "building" => PillTone::Info,
        _ => PillTone::Neutral,
    }
}

fn direct_flow_label(rule: &DeployRule, pr: &PullRequest, mode: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    if mode == "promote"
        && let Some(stg) = rule.staging.as_ref()
    {
        parts.push(stg.branch.clone());
    } else {
        parts.push(format!("PR #{}", pr.number));
    }
    if let Some(via) = rule.via.as_deref().filter(|s| !s.is_empty()) {
        parts.push(via.to_string());
    }
    parts.push(rule.prod.branch.clone());
    parts.join(" → ")
}

fn render_impact_chips(
    chips: &[(String, PillTone, Option<IconName>)],
    palette: &TpPalette,
) -> AnyElement {
    let mut row = h_flex().w_full().min_w_0().flex_wrap().items_center().gap_1p5();
    for (label, tone, icon) in chips {
        row = row.child(pill_badge(label.clone(), *tone, palette, icon.clone()));
    }
    row.into_any_element()
}

fn format_next_release_time(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "-".to_string();
    }
    let Ok(parsed) = DateTime::parse_from_rfc3339(trimmed) else {
        return trimmed.to_string();
    };
    let local = parsed.with_timezone(&Local);
    let weekday = match local.format("%u").to_string().as_str() {
        "1" => "월",
        "2" => "화",
        "3" => "수",
        "4" => "목",
        "5" => "금",
        "6" => "토",
        "7" => "일",
        _ => "",
    };
    format!(
        "{} ({weekday}) {}",
        local.format("%-m/%-d"),
        local.format("%H:%M")
    )
}

pub fn render_release_view(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let rel_state = &shell.release_state;

    let header = h_flex()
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
                        .child("배포"),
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
                    Button::new("release-refresh")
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
        return render_loading_or_error(shell, header, &palette);
    };

    let rules = parse_deploy_rules(dashboard);
    let modes = &dashboard.meta.modes;
    let release_at = release_at_from_state(dashboard);
    let hold = dashboard.meta.release_hold;
    let live: Vec<&Release> = dashboard
        .releases
        .iter()
        .filter(|r| is_live_release(r))
        .collect();
    let history: Vec<&Release> = dashboard
        .releases
        .iter()
        .filter(|r| !is_live_release(r))
        .collect();
    let train_repos: Vec<String> = rules
        .iter()
        .filter(|(_, r)| r.train)
        .map(|(n, _)| n.clone())
        .collect();
    let tickets_by_gid: HashMap<&str, &Ticket> = dashboard
        .tickets
        .iter()
        .map(|t| (t.gid.as_str(), t))
        .collect();
    let diffs: Vec<&StagingDiff> = dashboard
        .staging_diffs
        .iter()
        .filter(|d| d.verdict != StagingDiffVerdict::None.as_str())
        .collect();
    let cands = build_release_candidates(dashboard, &rules);

    // Compact rule & mode chips (tooltips keep full mode explanations without prose walls)
    let mut rule_chips = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .child(pill_badge("요청 → 5분 내 실행", PillTone::Neutral, &palette, None))
        .child(pill_badge("반영 확인 시 자동 완료", PillTone::Info, &palette, None))
        .child(pill_badge(
            "자동 롤백 없음",
            PillTone::Warning,
            &palette,
            Some(IconName::TriangleAlert),
        ));

    for (m_idx, (mode_key, help)) in MODE_HELP.iter().enumerate() {
        let label = modes
            .get(*mode_key)
            .cloned()
            .unwrap_or_else(|| (*mode_key).to_string());
        let tip = (*help).to_string();
        rule_chips = rule_chips.child(
            div()
                .id(("release-mode-chip", m_idx))
                .rounded_full()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .px_2p5()
                .py(rems(0.1875))
                .text_size(text_badge_size())
                .font_semibold()
                .text_color(palette.text_main)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .child(label),
        );
    }

    let intro = rule_chips;

    // Feedback banners
    let err_banner = rel_state.action_error.clone().map(|msg| {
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
                Button::new("release-err-dismiss")
                    .ghost()
                    .small()
                    .label("닫기")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.release_state.action_error = None;
                        cx.notify();
                    })),
            )
    });

    let notice_banner = rel_state.action_notice.clone().map(|msg| {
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
                Button::new("release-notice-dismiss")
                    .ghost()
                    .small()
                    .label("닫기")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.release_state.action_notice = None;
                        cx.notify();
                    })),
            )
    });

    // 1. Staging diffs section
    let diffs_section = render_staging_diffs_section(
        dashboard,
        &diffs,
        &rules,
        &release_at,
        rel_state,
        &theme,
        cx,
    );

    // 2. Live releases section
    let live_section = (!live.is_empty()).then(|| {
        render_live_releases_section(
            dashboard,
            &live,
            &rules,
            modes,
            &tickets_by_gid,
            rel_state,
            &palette,
            cx,
        )
    });

    // 3. Ticket deploy candidates section
    let tickets_section =
        render_ticket_deploys_section(dashboard, &cands, &rules, rel_state, &palette, cx);

    // 4. Repo rules section
    let rules_section =
        render_repo_rules_section(dashboard, &rules, modes, &release_at, rel_state, &theme, cx);

    let mut train_flows: Vec<String> = Vec::new();
    for name in &train_repos {
        if let Some(r) = rules.get(name) {
            let label = r.branch_flow().join(" → ");
            if !label.is_empty() && !train_flows.contains(&label) {
                train_flows.push(label);
            }
        }
    }

    // 5. Weekday train / hold section
    let train_section = render_train_section(
        dashboard,
        &train_repos,
        &train_flows,
        &release_at,
        hold,
        rel_state,
        &palette,
        cx,
    );

    // 6. Release history section
    let history_section =
        render_history_section(dashboard, &history, &rules, modes, rel_state, &palette, cx);

    let scroll_body = v_flex()
        .id("release-view-scroll")
        .flex_1()
        .min_h_0()
        .min_w_0()
        .w_full()
        .overflow_y_scrollbar()
        .gap_6()
        .pb_8()
        .child(intro)
        .when_some(err_banner, |col, b| col.child(b))
        .when_some(notice_banner, |col, b| col.child(b))
        .child(diffs_section)
        .when_some(live_section, |col, s| col.child(s))
        .child(tickets_section)
        .child(rules_section)
        .child(train_section)
        .child(history_section);

    v_flex()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .p_6()
        .gap_4()
        .child(header)
        .child(scroll_body)
        .into_any_element()
}

fn staged_count(dashboard: &DashboardState, repo: &str) -> usize {
    dashboard
        .staged_pr_urls
        .get(repo)
        .map(Vec::len)
        .unwrap_or(0)
}

fn staging_diff_compare_url(d: &StagingDiff) -> Option<String> {
    if d.verdict == StagingDiffVerdict::Error.as_str() {
        return None;
    }
    let gh = d.github.trim();
    let prod = d.prod_branch.trim();
    let stg = d.staging_branch.trim();
    if gh.is_empty() || prod.is_empty() || stg.is_empty() {
        return None;
    }
    Some(format!("https://github.com/{gh}/compare/{prod}...{stg}"))
}

fn repo_diff_compare_url(dashboard: &DashboardState, repo: &str) -> Option<String> {
    dashboard
        .staging_diffs
        .iter()
        .find(|d| d.repo == repo)
        .and_then(staging_diff_compare_url)
}

fn is_repo_all_deploy_busy(
    dashboard: &DashboardState,
    rel_state: &ReleaseViewState,
    repo: &str,
) -> bool {
    rel_state.busy
        || dashboard
            .releases
            .iter()
            .any(|x| x.repo == repo && x.mode.as_deref() == Some("all") && is_live_release(x))
}

#[allow(clippy::too_many_arguments)]
fn render_section_all_confirm_box(
    source_key: &'static str,
    confirm_id_prefix: &'static str,
    dashboard: &DashboardState,
    rules: &BTreeMap<String, DeployRule>,
    rel_state: &ReleaseViewState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> Option<AnyElement> {
    let Some(ReleaseConfirmAction::All { repo, source, .. }) = &rel_state.confirm_action else {
        return None;
    };
    if *source != source_key {
        return None;
    }
    let rule = rules.get(repo)?;
    render_all_deploy_button(
        source_key,
        confirm_id_prefix,
        0,
        repo,
        rule,
        dashboard,
        rel_state,
        palette,
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_all_deploy_button(
    ask_id_prefix: &'static str,
    confirm_id_prefix: &'static str,
    idx: usize,
    repo: &str,
    rule: &DeployRule,
    dashboard: &DashboardState,
    rel_state: &ReleaseViewState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> Option<AnyElement> {
    if !rule.has_mode("all") {
        return None;
    }
    let stg = rule.staging.as_ref()?;
    let busy_all = rel_state.busy
        || dashboard
            .releases
            .iter()
            .any(|x| x.repo == repo && x.mode.as_deref() == Some("all") && is_live_release(x));

    let asking_bump = match &rel_state.confirm_action {
        Some(ReleaseConfirmAction::All {
            repo: r,
            source,
            bump,
        }) if r == repo && *source == ask_id_prefix => Some(*bump),
        _ => None,
    };

    if let Some(bump) = asking_bump {
        let direct_commit_count = dashboard
            .staging_diffs
            .iter()
            .find(|d| d.repo == repo && d.verdict != StagingDiffVerdict::Error.as_str())
            .map(|d| {
                pending_diff_items(d)
                    .iter()
                    .filter(|i| i.kind == "commit")
                    .count()
            });
        let mut chips: Vec<(String, PillTone, Option<IconName>)> = vec![
            (rule.branch_flow().join(" → "), PillTone::Info, None),
            (
                format!("PR {}건", staged_count(dashboard, repo)),
                PillTone::Neutral,
                None,
            ),
            match direct_commit_count {
                Some(n) => (
                    format!("직접 커밋 {n}건"),
                    if n > 0 {
                        PillTone::Warning
                    } else {
                        PillTone::Neutral
                    },
                    None,
                ),
                None => (
                    "직접 커밋 포함 가능".to_string(),
                    PillTone::Warning,
                    None,
                ),
            },
        ];
        if let Some(pipe) = stg.pipeline.as_deref().filter(|s| !s.is_empty()) {
            chips.push((format!("CI {pipe} 통과 시 시작"), PillTone::Neutral, None));
        }
        if rule.version.as_deref().is_some_and(|s| !s.is_empty())
            || rule.prod.release.unwrap_or(false)
        {
            chips.push(("버전 태그".to_string(), PillTone::Info, None));
        }
        chips.push((
            "자동 롤백 없음".to_string(),
            PillTone::Warning,
            Some(IconName::TriangleAlert),
        ));
        let versionable = rule.supports_version_bump();
        let current_ver = dashboard.meta.repo_versions.get(repo).map(String::as_str);
        let repo_for_bump = repo.to_string();
        let repo_for_confirm = repo.to_string();

        return Some(render_deploy_confirm_box(
            confirm_id_prefix,
            idx,
            &chips,
            "전체 배포",
            versionable,
            rule,
            current_ver,
            bump,
            busy_all,
            palette,
            move |next_bump, this, cx| {
                this.release_state.confirm_action = Some(ReleaseConfirmAction::All {
                    repo: repo_for_bump.clone(),
                    source: ask_id_prefix,
                    bump: next_bump,
                });
                cx.notify();
            },
            move |chosen_bump, this, cx| {
                this.submit_deploy(
                    DeployRequest {
                        mode: "all".to_string(),
                        ticket: None,
                        repo: Some(repo_for_confirm.clone()),
                        pr_url: None,
                        bump: versionable.then_some(chosen_bump),
                    },
                    cx,
                );
            },
            cx,
        ));
    }

    let repo_ask = repo.to_string();
    Some(
        Button::new((ask_id_prefix, idx))
            .secondary()
            .disabled(busy_all)
            .label("staging 전체 → prod")
            .on_click(cx.listener(move |this, _, _, cx| {
                this.release_state.confirm_action = Some(ReleaseConfirmAction::All {
                    repo: repo_ask.clone(),
                    source: ask_id_prefix,
                    bump: VersionBump::Patch,
                });
                cx.notify();
            }))
            .into_any_element(),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_deploy_confirm_box<FBump, FConfirm>(
    id_prefix: &'static str,
    idx: usize,
    chips: &[(String, PillTone, Option<IconName>)],
    confirm_label: &'static str,
    versionable: bool,
    rule: &DeployRule,
    current_version: Option<&str>,
    bump: VersionBump,
    disabled: bool,
    palette: &TpPalette,
    on_bump: FBump,
    on_confirm: FConfirm,
    cx: &mut Context<DesktopShell>,
) -> AnyElement
where
    FBump: Fn(VersionBump, &mut DesktopShell, &mut Context<DesktopShell>) + Clone + 'static,
    FConfirm: Fn(VersionBump, &mut DesktopShell, &mut Context<DesktopShell>) + 'static,
{
    let next_ver = if versionable {
        preview_next_version(current_version, bump)
    } else {
        None
    };
    let bump_help = if rule.prod.release.unwrap_or(false) {
        if bump == VersionBump::Patch {
            "기본값: minor/major 라벨 없이 patch로 릴리즈해요".to_string()
        } else {
            format!("배포 PR에 '{bump}' 라벨을 자동으로 붙여요")
        }
    } else {
        "package.json 버전을 선택한 단위로 올려요".to_string()
    };

    let mut box_el = v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .rounded_lg()
        .border_1()
        .border_color(palette.primary_scale.s200)
        .bg(palette.primary_scale.s50)
        .p_3()
        .child(render_impact_chips(chips, palette));

    if versionable {
        let mut seg = h_flex().gap_1().items_center();
        for (b_idx, opt) in VersionBump::ALL.iter().enumerate() {
            let opt_val = *opt;
            let active = bump == opt_val;
            let cb = on_bump.clone();
            seg = seg.child(
                div()
                    .id((id_prefix, idx * 10 + b_idx + 1))
                    .cursor_pointer()
                    .rounded_md()
                    .border_1()
                    .border_color(if active {
                        palette.primary
                    } else {
                        palette.border
                    })
                    .bg(if active {
                        palette.primary
                    } else {
                        palette.surface
                    })
                    .text_color(if active {
                        palette.white
                    } else {
                        palette.text_main
                    })
                    .px_2p5()
                    .py_1()
                    .text_size(text_badge_size())
                    .font_semibold()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cb(opt_val, this, cx);
                    }))
                    .child(opt_val.as_str()),
            );
        }

        box_el = box_el.child(
            v_flex()
                .gap_1p5()
                .rounded_md()
                .border_1()
                .border_color(palette.primary_scale.s200)
                .bg(palette.surface)
                .p_2p5()
                .child(
                    h_flex()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child("버전 올림"),
                        )
                        .when_some(
                            current_version.zip(next_ver.as_deref()),
                            |row, (cur, nxt)| {
                                row.child(
                                    div()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(palette.primary_scale.s200)
                                        .bg(palette.primary_scale.s50)
                                        .px_1p5()
                                        .py_0p5()
                                        .text_size(text_badge_size())
                                        .font_semibold()
                                        .text_color(palette.primary_scale.s700)
                                        .child(format!("{cur} → {nxt}")),
                                )
                            },
                        ),
                )
                .child(seg)
                .child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(bump_help),
                ),
        );
    }

    box_el = box_el.child(
        h_flex()
            .gap_2()
            .child(
                Button::new((id_prefix, idx * 10 + 8))
                    .primary()
                    .disabled(disabled)
                    .label(confirm_label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        on_confirm(bump, this, cx);
                    })),
            )
            .child(
                Button::new((id_prefix, idx * 10 + 9))
                    .secondary()
                    .label("취소")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.release_state.confirm_action = None;
                        cx.notify();
                    })),
            ),
    );

    box_el.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_staging_diffs_section(
    dashboard: &DashboardState,
    diffs: &[&StagingDiff],
    rules: &BTreeMap<String, DeployRule>,
    release_at: &str,
    rel_state: &ReleaseViewState,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let last_scan = dashboard
        .meta
        .last_diff_scan
        .as_deref()
        .map(format_relative_time)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "-".to_string());

    let header = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .justify_between()
        .items_baseline()
        .gap_2()
        .child(
            div()
                .text_base()
                .font_bold()
                .text_color(palette.text_main)
                .child("staging에 있고 프로덕션에 없는 것"),
        )
        .child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child(format!("마지막 비교 {last_scan} · 10분마다")),
        );

    if diffs.is_empty() {
        let empty = if dashboard.meta.last_diff_scan.is_some() {
            "모든 레포의 staging이 프로덕션과 같아요."
        } else {
            "아직 비교 전이에요. 자동화(tp tick)가 10분마다 비교해요."
        };
        return v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(header)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .rounded_xl()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_5()
                    .text_center()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child(empty),
            )
            .into_any_element();
    }

    let table_header = h_flex()
        .w_full()
        .min_w_0()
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
        .child(div().w(rems(DIFF_COL_REPO_REMS)).flex_shrink_0().child("레포"))
        .child(div().w(rems(DIFF_COL_STATUS_REMS)).flex_shrink_0().child("상태"))
        .child(div().flex_1().min_w(rems(DIFF_COL_SUMMARY_MIN_REMS)).child("변경 요약"))
        .child(div().w(rems(DIFF_COL_DETAIL_REMS)).flex_shrink_0().child("상세"))
        .child(div().w(rems(DIFF_COL_DEPLOY_REMS)).flex_shrink_0().child("배포"));

    let mut table_body = v_flex().w_full().min_w_0();
    for (idx, d) in diffs.iter().enumerate() {
        let rule = rules.get(&d.repo);
        let items = parse_diff_items(d.items_json.as_deref());
        let pending = pending_diff_items(d);
        let live_n = items.iter().filter(|i| i.live.unwrap_or(false)).count();
        let ticket_n = pending.iter().filter(|i| i.kind == "ticket").count();
        let pr_n = pending.iter().filter(|i| i.kind == "pr").count();
        let commit_n = pending.iter().filter(|i| i.kind == "commit").count();
        let (vl, vs) = diff_verdict_meta(&d.verdict);
        let has_work = !pending.is_empty() || d.verdict == StagingDiffVerdict::Error.as_str();
        let note_md = d.note_md.as_deref().filter(|s| !s.trim().is_empty());
        let note_fresh = note_md.is_some()
            && d.note_head.is_some()
            && d.note_head == d.staging_head;
        let note_expanded = note_md.is_some() && rel_state.is_note_expanded(&d.repo);
        let items_expanded = !items.is_empty() && rel_state.expanded_diff_items.contains(&d.repo);
        let hotfix_count = d.hotfixes.unwrap_or(0).max(0);
        let has_hotfixes = hotfix_count > 0;
        let hotfixes_expanded =
            has_hotfixes && rel_state.expanded_diff_hotfixes.contains(&d.repo);
        let asking_all = matches!(
            &rel_state.confirm_action,
            Some(ReleaseConfirmAction::All { repo, source, .. })
                if repo == &d.repo && *source == "diff-all-ask"
        );

        let mut badges = h_flex()
            .w(rems(DIFF_COL_STATUS_REMS))
            .flex_shrink_0()
            .min_w_0()
            .overflow_hidden()
            .flex_wrap()
            .items_center()
            .gap_1p5();
        badges = badges.child(pill_badge(
            if has_work { vl } else { "새로 나갈 것 없음" },
            if has_work {
                tone_to_pill(vs)
            } else {
                PillTone::Neutral
            },
            &palette,
            None,
        ));

        if let Some(level) = d.note_level.as_deref()
            && note_fresh
            && let Some((nl, nt)) = note_level_meta(level)
        {
            badges = badges.child(pill_badge(nl, tone_to_pill(nt), &palette, None));
        } else if note_md.is_some() && !note_fresh {
            badges = badges.child(pill_badge(
                "AI 메모는 이전 staging 기준",
                PillTone::Neutral,
                &palette,
                None,
            ));
        }

        let summary_el: AnyElement = {
            let mut chips = h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_1p5();

            if d.verdict == StagingDiffVerdict::Error.as_str() {
                chips = chips.child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .text_size(text_badge_size())
                        .font_medium()
                        .text_color(palette.danger.s700)
                        .child(d.error.clone().unwrap_or_else(|| "비교 실패".to_string())),
                );
            } else {
                let compare_url = format!(
                    "https://github.com/{}/compare/{}...{}",
                    d.github, d.prod_branch, d.staging_branch
                );
                chips = chips
                    .child(
                        div()
                            .id(("diff-compare-link", idx))
                            .cursor_pointer()
                            .rounded_full()
                            .bg(palette.primary_scale.s100)
                            .px_2p5()
                            .py(rems(0.1875))
                            .text_size(text_badge_size())
                            .font_semibold()
                            .text_color(palette.primary_scale.s800)
                            .hover(|s| s.bg(palette.primary_scale.s200))
                            .on_click(move |_, _, cx| {
                                cx.open_url(&compare_url);
                            })
                            .child(format!("{}...{}", d.prod_branch, d.staging_branch)),
                    )
                    .child(pill_badge(
                        format!("커밋 {}", d.ahead.unwrap_or(0)),
                        PillTone::Neutral,
                        &palette,
                        None,
                    ))
                    .child(pill_badge(
                        format!("티켓 {ticket_n}"),
                        if ticket_n > 0 {
                            PillTone::Info
                        } else {
                            PillTone::Neutral
                        },
                        &palette,
                        None,
                    ))
                    .child(pill_badge(
                        format!("PR {pr_n}"),
                        PillTone::Neutral,
                        &palette,
                        None,
                    ));

                if commit_n > 0 {
                    chips = chips.child(pill_badge(
                        format!("직접 커밋 {commit_n}"),
                        PillTone::Warning,
                        &palette,
                        None,
                    ));
                }
                if live_n > 0 {
                    chips = chips.child(pill_badge(
                        format!("반영됨 {live_n}"),
                        PillTone::Success,
                        &palette,
                        None,
                    ));
                }
                if let Some(oldest) = d.oldest_at.as_deref() {
                    let ago = format_relative_time(oldest);
                    if !ago.is_empty() {
                        chips = chips.child(pill_badge(
                            format!("가장 오래됨 {ago}"),
                            PillTone::Neutral,
                            &palette,
                            None,
                        ));
                    }
                }
                if let Some(pipe) = d.pipeline.as_deref().filter(|s| !s.is_empty()) {
                    chips = chips.child(pill_badge(
                        format!("CI {pipe}"),
                        pipeline_pill_tone(pipe),
                        &palette,
                        None,
                    ));
                }
            }
            if has_hotfixes {
                let repo_toggle = d.repo.clone();
                chips = chips.child(
                    h_flex()
                        .id(("diff-hotfix-toggle", idx))
                        .cursor_pointer()
                        .items_center()
                        .gap_1()
                        .rounded_full()
                        .border_1()
                        .border_color(palette.warning.s300)
                        .bg(if hotfixes_expanded {
                            palette.warning.s200
                        } else {
                            palette.warning.s100
                        })
                        .px_2p5()
                        .py(rems(0.1875))
                        .text_size(text_badge_size())
                        .font_semibold()
                        .text_color(palette.warning.s800)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.release_state.toggle_hotfixes(&repo_toggle);
                            cx.notify();
                        }))
                        .child(Icon::new(IconName::TriangleAlert).size(rems(0.75)))
                        .child(format!("{} 전용 +{hotfix_count}", d.prod_branch))
                        .child(
                            Icon::new(if hotfixes_expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .size(rems(0.75)),
                        ),
                );
            }
            if let Some(via_ahead) = d.via_ahead
                && via_ahead > 0
            {
                let via_name = rule.and_then(|r| r.via.as_deref()).unwrap_or("via");
                chips = chips.child(pill_badge(
                    format!("{via_name} 미반영 +{via_ahead}"),
                    PillTone::Warning,
                    &palette,
                    Some(IconName::TriangleAlert),
                ));
            }

            chips.into_any_element()
        };

        let diff_menu_ctx = ReleaseRowMenuContext {
            deploy_actions: if !pending.is_empty()
                && rule.is_some_and(|r| r.has_mode("all") && r.staging.is_some())
            {
                vec![ReleaseDeployMenuAction::All {
                    repo: d.repo.clone(),
                    source: "diff-all-ask",
                }]
            } else {
                Vec::new()
            },
            deploy_busy: is_repo_all_deploy_busy(dashboard, rel_state, &d.repo),
            diff_url: staging_diff_compare_url(d),
            pr_url: None,
            pr_label: None,
            commit_url: None,
            commit_sha: d.staging_head.clone(),
        };

        let summary_col = v_flex()
            .flex_1()
            .min_w(rems(DIFF_COL_SUMMARY_MIN_REMS))
            .overflow_hidden()
            .gap_1()
            .child(summary_el);

        let note_ago = d
            .note_at
            .as_deref()
            .map(format_relative_time)
            .unwrap_or_default();

        let mut detail_col = h_flex()
            .w(rems(DIFF_COL_DETAIL_REMS))
            .flex_shrink_0()
            .min_w_0()
            .overflow_hidden()
            .flex_wrap()
            .items_center()
            .gap_1p5();

        if note_md.is_some() {
            let repo_toggle = d.repo.clone();
            detail_col = detail_col.child(
                h_flex()
                    .id(("diff-note-toggle", idx))
                    .cursor_pointer()
                    .items_center()
                    .gap_1()
                    .rounded_md()
                    .border_1()
                    .border_color(if note_expanded {
                        palette.primary_scale.s200
                    } else {
                        palette.border
                    })
                    .bg(if note_expanded {
                        palette.primary_scale.s50
                    } else {
                        palette.surface
                    })
                    .px_2()
                    .py_1()
                    .text_size(text_badge_size())
                    .font_semibold()
                    .text_color(if note_expanded {
                        palette.primary_scale.s700
                    } else {
                        palette.text_main
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.release_state.toggle_note(&repo_toggle);
                        cx.notify();
                    }))
                    .child(
                        Icon::new(if note_expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(rems(0.8)),
                    )
                    .child(format!("AI 메모 ({note_ago})")),
            );
        }

        if !items.is_empty() {
            let repo_toggle = d.repo.clone();
            detail_col = detail_col.child(
                h_flex()
                    .id(("diff-items-toggle", idx))
                    .cursor_pointer()
                    .items_center()
                    .gap_1()
                    .rounded_md()
                    .border_1()
                    .border_color(if items_expanded {
                        palette.primary_scale.s200
                    } else {
                        palette.border
                    })
                    .bg(if items_expanded {
                        palette.primary_scale.s50
                    } else {
                        palette.surface
                    })
                    .px_2()
                    .py_1()
                    .text_size(text_badge_size())
                    .font_semibold()
                    .text_color(if items_expanded {
                        palette.primary_scale.s700
                    } else {
                        palette.text_main
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.release_state.toggle_items(&repo_toggle);
                        cx.notify();
                    }))
                    .child(
                        Icon::new(if items_expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(rems(0.8)),
                    )
                    .child(format!("포함 항목 {}", items.len())),
            );
        }

        if note_md.is_none() && items.is_empty() {
            detail_col = detail_col.child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child("-"),
            );
        }

        let all_btn = if !pending.is_empty()
            && let Some(r) = rule
        {
            render_all_deploy_button(
                "diff-all-ask",
                "diff-all-confirm",
                idx,
                &d.repo,
                r,
                dashboard,
                rel_state,
                &palette,
                cx,
            )
        } else {
            None
        };

        let (inline_btn, expanded_confirm) = if asking_all {
            (None, all_btn)
        } else {
            (all_btn, None)
        };

        let deploy_col: AnyElement = if !pending.is_empty()
            && let Some(r) = rule
        {
            let train_label = if r.train {
                format!("평일 {release_at} 자동 배포 대상")
            } else {
                "자동 배포 없음".to_string()
            };
            v_flex()
                .w(rems(DIFF_COL_DEPLOY_REMS))
                .flex_shrink_0()
                .min_w_0()
                .overflow_hidden()
                .gap_1p5()
                .child(
                    div()
                        .min_w_0()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(train_label),
                )
                .when_some(inline_btn, |col, b| col.child(b))
                .into_any_element()
        } else {
            div()
                .w(rems(DIFF_COL_DEPLOY_REMS))
                .flex_shrink_0()
                .min_w_0()
                .overflow_hidden()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child("-")
                .into_any_element()
        };

        let repo_tooltip = d.repo.clone();
        let main_row = h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap_3()
            .px_3p5()
            .py_2p5()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    this.open_context_menu(
                        ev.position,
                        build_release_row_menu_items(&diff_menu_ctx),
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .id(("diff-repo-name", idx))
                    .w(rems(DIFF_COL_REPO_REMS))
                    .flex_shrink_0()
                    .min_w_0()
                    .overflow_hidden()
                    .truncate()
                    .text_sm()
                    .font_bold()
                    .text_color(palette.text_main)
                    .tooltip(move |window, cx| Tooltip::new(repo_tooltip.clone()).build(window, cx))
                    .child(d.repo.clone()),
            )
            .child(badges)
            .child(summary_col)
            .child(detail_col)
            .child(deploy_col);

        let mut row_group = v_flex()
            .w_full()
            .min_w_0()
            .when(idx > 0, |row| row.border_t_1().border_color(palette.border))
            .child(main_row);

        if expanded_confirm.is_some() || hotfixes_expanded || note_expanded || items_expanded {
            let mut expanded_area = v_flex()
                .w_full()
                .min_w_0()
                .gap_2p5()
                .border_t_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .px_4()
                .py_3();

            if let Some(confirm_box) = expanded_confirm {
                expanded_area = expanded_area.child(confirm_box);
            }

            if hotfixes_expanded {
                let hotfix_url = format!(
                    "https://github.com/{}/compare/{}...{}",
                    d.github, d.staging_branch, d.prod_branch
                );
                expanded_area = expanded_area.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.warning.s200)
                        .bg(palette.warning.s50)
                        .px_3p5()
                        .py_2p5()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(text_badge_size())
                                        .font_semibold()
                                        .text_color(palette.warning.s800)
                                        .child(Icon::new(IconName::TriangleAlert).size(rems(0.85)))
                                        .child(format!(
                                            "{} 전용 커밋 +{hotfix_count}개",
                                            d.prod_branch
                                        )),
                                )
                                .child(pill_badge(
                                    "staging 미반영",
                                    PillTone::Warning,
                                    &palette,
                                    None,
                                ))
                                .child(pill_badge(
                                    "배포 전 충돌 확인",
                                    PillTone::Neutral,
                                    &palette,
                                    None,
                                )),
                        )
                        .child(
                            div()
                                .id(("diff-hotfix-github", idx))
                                .cursor_pointer()
                                .text_size(text_badge_size())
                                .font_semibold()
                                .text_color(palette.primary)
                                .on_click(move |_, _, cx| {
                                    cx.open_url(&hotfix_url);
                                })
                                .child("GitHub에서 핫픽스 커밋 비교 ↗"),
                        ),
                );
            }

            if note_expanded
                && let Some(md_text) = note_md
            {
                expanded_area = expanded_area.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1p5()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .px_3p5()
                        .py_2p5()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(format!("AI 메모 ({note_ago})")),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(text_badge_size())
                                .text_color(palette.text_main)
                                .child(md_text.to_string()),
                        ),
                );
            }

            if items_expanded {
                let mut list = v_flex().w_full().min_w_0().gap_1();
                for (item_idx, item) in items.iter().enumerate() {
                    list = list.child(render_diff_item_line(
                        idx * 1_000 + item_idx,
                        item,
                        &d.github,
                        &palette,
                        cx,
                    ));
                }
                expanded_area = expanded_area.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1p5()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .px_3p5()
                        .py_2p5()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(format!("포함 항목 {}", items.len())),
                        )
                        .child(list),
                );
            }

            row_group = row_group.child(expanded_area);
        }

        table_body = table_body.child(row_group);
    }

    let table_inner = v_flex()
        .flex_1()
        .w_full()
        .min_w(rems(DIFF_TABLE_MIN_WIDTH_REMS))
        .child(table_header)
        .child(table_body);

    let table_card = div()
        .w_full()
        .min_w_0()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden()
        .child(HorizontalScrollRow::new("release-diffs-table-scroll").child(table_inner));

    v_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .child(header)
        .child(table_card)
        .into_any_element()
}

fn render_diff_item_line(
    item_id: usize,
    item: &DiffItem,
    github: &str,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let is_live = item.live.unwrap_or(false);
    let text_color = if is_live {
        palette.text_muted
    } else {
        palette.text_main
    };

    let (ref_label, ref_url) = if let Some(num) = item.number {
        (
            format!("#{num}"),
            format!("https://github.com/{github}/pull/{num}"),
        )
    } else {
        let short_sha: String = item.sha.chars().take(7).collect();
        (
            short_sha,
            format!("https://github.com/{github}/commit/{}", item.sha),
        )
    };

    let gh = github.trim();
    let item_menu_ctx = ReleaseRowMenuContext {
        deploy_actions: Vec::new(),
        deploy_busy: false,
        diff_url: None,
        pr_url: (!gh.is_empty())
            .then(|| item.number.map(|num| format!("https://github.com/{gh}/pull/{num}")))
            .flatten(),
        pr_label: item
            .number
            .map(|num| format!("PR #{num} 브라우저에서 열기")),
        commit_url: (!gh.is_empty() && item.number.is_none() && !item.sha.trim().is_empty())
            .then(|| format!("https://github.com/{gh}/commit/{}", item.sha)),
        commit_sha: (!item.sha.trim().is_empty()).then(|| item.sha.clone()),
    };

    let kind_el: AnyElement = if item.kind == "ticket"
        && let Some(url) = item.url.clone()
    {
        let key_text = item.key.clone().unwrap_or_else(|| "티켓".to_string());
        div()
            .id(("diff-item-ticket", item_id))
            .cursor_pointer()
            .flex_shrink_0()
            .text_color(palette.primary)
            .on_click(move |_, _, cx| {
                cx.open_url(&url);
            })
            .child(key_text)
            .into_any_element()
    } else {
        let kind_label = match item.kind.as_str() {
            "pr" => "PR",
            "commit" => "직접 커밋",
            _ => "머지",
        };
        div()
            .flex_shrink_0()
            .text_color(palette.text_muted)
            .child(kind_label)
            .into_any_element()
    };

    let title_text = item
        .title
        .as_deref()
        .filter(|s| !s.is_empty())
        .or(item.msg.as_deref())
        .unwrap_or("")
        .to_string();

    h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .items_start()
        .text_size(text_badge_size())
        .text_color(text_color)
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                this.open_context_menu(
                    ev.position,
                    build_release_row_menu_items(&item_menu_ctx),
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .id(("diff-item-ref", item_id))
                .cursor_pointer()
                .flex_shrink_0()
                .text_color(palette.primary)
                .on_click(move |_, _, cx| {
                    cx.open_url(&ref_url);
                })
                .child(ref_label),
        )
        .child(kind_el)
        .child(div().flex_1().min_w_0().child(title_text))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_live_releases_section(
    dashboard: &DashboardState,
    live: &[&Release],
    rules: &BTreeMap<String, DeployRule>,
    modes: &HashMap<String, String>,
    tickets_by_gid: &HashMap<&str, &Ticket>,
    rel_state: &ReleaseViewState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut rows = v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden();

    for (idx, r) in live.iter().enumerate() {
        let prs = parse_release_prs(r.prs_json.as_deref());
        let (status_label, status_tone) = release_status_meta(&r.status);
        let rel_bump = release_bump(r);
        let show_bump = rel_bump.is_some_and(|b| {
            b != VersionBump::Patch
                || rules
                    .get(&r.repo)
                    .is_some_and(DeployRule::supports_version_bump)
                || r.version.as_deref().is_some_and(|s| !s.is_empty())
        });
        let mode_label = r
            .mode
            .as_deref()
            .map(|m| modes.get(m).map(String::as_str).unwrap_or(m))
            .unwrap_or("평일 자동 배포");
        let version_suffix = r
            .version
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|v| format!(" v{v}"))
            .unwrap_or_default();
        let req_ago = r
            .requested_at
            .as_deref()
            .or(r.started_at.as_deref())
            .map(format_relative_time)
            .unwrap_or_else(|| "-".to_string());

        let can_cancel =
            r.status == "requested" || (r.status == "pending" && r.mode.is_none());
        let confirming_cancel =
            rel_state.confirm_action == Some(ReleaseConfirmAction::CancelDeploy(r.id));

        let mut target_row = h_flex().flex_wrap().items_center().gap_2();
        if let Some(tgid) = r.ticket_gid.as_deref() {
            if let Some(t) = tickets_by_gid.get(tgid) {
                let key = t.key.clone();
                if !t.url.trim().is_empty() {
                    let url = t.url.clone();
                    target_row = target_row.child(
                        div()
                            .id(("live-rel-ticket", idx))
                            .cursor_pointer()
                            .text_size(text_badge_size())
                            .font_semibold()
                            .text_color(palette.primary)
                            .on_click(move |_, _, cx| {
                                cx.open_url(&url);
                            })
                            .child(key),
                    );
                } else {
                    target_row = target_row.child(
                        div()
                            .text_size(text_badge_size())
                            .font_semibold()
                            .text_color(palette.text_main)
                            .child(key),
                    );
                }
            } else {
                target_row = target_row.child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(tgid.to_string()),
                );
            }
        }
        if r.ticket_gid.is_none() || r.mode.as_deref() == Some("promote") {
            for (p_idx, p) in prs.iter().enumerate() {
                let url = p.url.clone();
                target_row = target_row.child(
                    div()
                        .id(("live-rel-pr", idx * 100 + p_idx))
                        .cursor_pointer()
                        .text_size(text_badge_size())
                        .text_color(palette.primary)
                        .on_click(move |_, _, cx| {
                            cx.open_url(&url);
                        })
                        .child(format!("#{}", p.number)),
                );
            }
        }
        if let Some(rel_pr) = r.release_pr_url.clone() {
            let num = rel_pr.rsplit('/').next().unwrap_or("PR").to_string();
            target_row = target_row.child(
                div()
                    .id(("live-rel-pr-url", idx))
                    .cursor_pointer()
                    .text_size(text_badge_size())
                    .text_color(palette.primary)
                    .on_click(move |_, _, cx| {
                        cx.open_url(&rel_pr);
                    })
                    .child(format!("#{num}")),
            );
        }

        let cancel_el = can_cancel.then(|| {
            let rel_id = r.id;
            if confirming_cancel {
                let chips: Vec<(String, PillTone, Option<IconName>)> = if r.mode.is_some() {
                    vec![
                        (
                            "배포 요청 취소".to_string(),
                            PillTone::Warning,
                            Some(IconName::TriangleAlert),
                        ),
                        (r.repo.clone(), PillTone::Neutral, None),
                    ]
                } else {
                    vec![
                        (
                            "오늘 자동 배포 취소".to_string(),
                            PillTone::Warning,
                            Some(IconName::TriangleAlert),
                        ),
                        ("PR은 staging 유지".to_string(), PillTone::Neutral, None),
                    ]
                };
                v_flex()
                    .gap_1p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.warning.s200)
                    .bg(palette.warning.s50)
                    .p_2p5()
                    .child(render_impact_chips(&chips, palette))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Button::new(("live-cancel-ok", idx))
                                    .danger()
                                    .disabled(rel_state.busy)
                                    .label(if r.mode.is_some() {
                                        "요청 취소"
                                    } else {
                                        "배포 취소"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.cancel_deploy_request(rel_id, cx);
                                    })),
                            )
                            .child(
                                Button::new(("live-cancel-no", idx))
                                    .secondary()
                                    .label("닫기")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.release_state.confirm_action = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element()
            } else {
                Button::new(("live-cancel-ask", idx))
                    .secondary()
                    .disabled(rel_state.busy)
                    .label("취소")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.release_state.confirm_action =
                            Some(ReleaseConfirmAction::CancelDeploy(rel_id));
                        cx.notify();
                    }))
                    .into_any_element()
            }
        });

        let rel_pr_url = r
            .release_pr_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let first_pr = prs
            .iter()
            .find(|p| !p.url.trim().is_empty());
        let live_menu_ctx = ReleaseRowMenuContext {
            deploy_actions: if rules
                .get(&r.repo)
                .is_some_and(|rule| rule.has_mode("all") && rule.staging.is_some())
            {
                vec![ReleaseDeployMenuAction::All {
                    repo: r.repo.clone(),
                    source: "live-all-ask",
                }]
            } else {
                Vec::new()
            },
            deploy_busy: is_repo_all_deploy_busy(dashboard, rel_state, &r.repo),
            diff_url: repo_diff_compare_url(dashboard, &r.repo),
            pr_url: rel_pr_url
                .clone()
                .or_else(|| first_pr.map(|p| p.url.trim().to_string())),
            pr_label: if rel_pr_url.is_some() {
                Some("배포 PR 브라우저에서 열기".to_string())
            } else {
                first_pr.map(|p| format!("PR #{} 브라우저에서 열기", p.number))
            },
            commit_url: None,
            commit_sha: r.merge_sha.clone(),
        };

        rows = rows.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .justify_between()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .when(idx > 0, |row| row.border_t_1().border_color(palette.border))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        this.open_context_menu(
                            ev.position,
                            build_release_row_menu_items(&live_menu_ctx),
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
                        .gap_2p5()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(format!("#{}", r.id)),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(format!("{mode_label}{version_suffix}")),
                        )
                        .when(show_bump, |row| {
                            if let Some(b) = rel_bump {
                                row.child(pill_badge(
                                    b.as_str(),
                                    tone_to_pill(bump_tone(b)),
                                    palette,
                                    None,
                                ))
                            } else {
                                row
                            }
                        })
                        .child(pill_badge(r.repo.clone(), PillTone::Neutral, palette, None))
                        .child(target_row)
                        .child(pill_badge(
                            status_label,
                            tone_to_pill(status_tone),
                            palette,
                            None,
                        ))
                        .when_some(r.step.clone().filter(|s| !s.is_empty()), |row, step| {
                            row.child(
                                div()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(step),
                            )
                        })
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(req_ago),
                        ),
                )
                .when_some(cancel_el, |row, el| row.child(el)),
        );
    }

    let live_all_confirm = render_section_all_confirm_box(
        "live-all-ask",
        "live-all-confirm",
        dashboard,
        rules,
        rel_state,
        palette,
        cx,
    );

    v_flex()
        .w_full()
        .gap_3()
        .child(
            div()
                .text_base()
                .font_bold()
                .text_color(palette.text_main)
                .child("진행 중"),
        )
        .when_some(live_all_confirm, |col, el| col.child(el))
        .child(rows)
        .into_any_element()
}

fn render_ticket_deploys_section(
    dashboard: &DashboardState,
    cands: &[tp_core::ReleaseCandidate],
    rules: &BTreeMap<String, DeployRule>,
    rel_state: &ReleaseViewState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let header = div()
        .text_base()
        .font_bold()
        .text_color(palette.text_main)
        .child("티켓 배포");

    if cands.is_empty() {
        return v_flex()
            .w_full()
            .gap_3()
            .child(header)
            .child(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_5()
                    .text_center()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("AI 리뷰 \"괜찮음\"을 받았거나 배포를 기다리는 staging PR이 여기에 나와요."),
            )
            .into_any_element();
    }

    let mut list = v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden();

    for (idx, cand) in cands.iter().enumerate() {
        let t = &cand.ticket;
        let pr = &cand.pr;
        let (st_label, st_tone) = stage_meta(&t.stage);
        let pr_url = pr.url.clone();
        let base_str = pr.base.as_deref().unwrap_or("-");

        let key_tooltip = t.key.clone();
        let ticket_key_el: AnyElement = if !t.url.trim().is_empty() {
            let t_url = t.url.clone();
            div()
                .id(("rel-cand-ticket", idx))
                .cursor_pointer()
                .min_w_0()
                .max_w_full()
                .truncate()
                .text_size(text_secondary_size())
                .font_semibold()
                .text_color(palette.primary)
                .tooltip(move |window, cx| Tooltip::new(key_tooltip.clone()).build(window, cx))
                .on_click(move |_, _, cx| {
                    cx.open_url(&t_url);
                })
                .child(t.key.clone())
                .into_any_element()
        } else {
            div()
                .id(("rel-cand-ticket-text", idx))
                .min_w_0()
                .max_w_full()
                .truncate()
                .text_size(text_secondary_size())
                .font_semibold()
                .text_color(palette.text_main)
                .tooltip(move |window, cx| Tooltip::new(key_tooltip.clone()).build(window, cx))
                .child(t.key.clone())
                .into_any_element()
        };

        let actions = render_ticket_deploy_actions(
            idx,
            t,
            pr,
            cand.staged,
            dashboard,
            rules,
            rel_state,
            palette,
            cx,
        );

        let mut cand_deploy_actions = Vec::new();
        if let Some(rule) = rules.get(&pr.repo) {
            if !cand.staged && pr.staging_deploy_error.is_none() {
                let can_staging = rule.has_mode("staging")
                    && rule
                        .staging
                        .as_ref()
                        .is_some_and(|s| pr.base.as_deref() == Some(s.branch.as_str()));
                let can_preview =
                    !can_staging && rule.has_mode("staging") && rule.preview_label.is_some();
                if can_staging || can_preview {
                    cand_deploy_actions.push(ReleaseDeployMenuAction::TicketStaging {
                        ticket_gid: t.gid.clone(),
                        pr_url: pr.url.clone(),
                        is_preview: !can_staging,
                    });
                }
                if rule.has_mode("direct") && pr.direct_deploy_error.is_none() {
                    cand_deploy_actions.push(ReleaseDeployMenuAction::TicketDirect {
                        ticket_gid: t.gid.clone(),
                        pr_url: pr.url.clone(),
                    });
                }
            } else if cand.staged
                && rule.has_mode("promote")
                && !pr.awaiting_milestone_round.unwrap_or(false)
            {
                cand_deploy_actions.push(ReleaseDeployMenuAction::TicketPromote {
                    ticket_gid: t.gid.clone(),
                    pr_url: pr.url.clone(),
                });
            }
        }
        let cand_menu_ctx = ReleaseRowMenuContext {
            deploy_actions: cand_deploy_actions,
            deploy_busy: rel_state.busy || live_release_of(dashboard, &t.gid).is_some(),
            diff_url: repo_diff_compare_url(dashboard, &pr.repo),
            pr_url: (!pr.url.trim().is_empty()).then(|| pr.url.clone()),
            pr_label: Some(format!("PR #{} 브라우저에서 열기", pr.number)),
            commit_url: None,
            commit_sha: pr.head_sha.clone(),
        };

        list = list.child(
            v_flex()
                .w_full()
                .gap_2p5()
                .px_4()
                .py_3p5()
                .when(idx > 0, |row| row.border_t_1().border_color(palette.border))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        this.open_context_menu(
                            ev.position,
                            build_release_row_menu_items(&cand_menu_ctx),
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap_3()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .max_w_full()
                                .child(ticket_key_el)
                                .child(pill_badge(
                                    st_label,
                                    tone_to_pill(st_tone),
                                    palette,
                                    None,
                                ))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_medium()
                                        .text_color(palette.text_main)
                                        .child(t.name.clone()),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .flex_shrink_0()
                                .child(pill_badge(
                                    pr.repo.clone(),
                                    PillTone::Neutral,
                                    palette,
                                    None,
                                ))
                                .child(
                                    div()
                                        .id(("rel-cand-pr", idx))
                                        .cursor_pointer()
                                        .text_size(text_badge_size())
                                        .font_semibold()
                                        .text_color(palette.primary)
                                        .on_click(move |_, _, cx| {
                                            cx.open_url(&pr_url);
                                        })
                                        .child(format!("#{}", pr.number)),
                                )
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_muted)
                                        .child(format!("→ {base_str}")),
                                ),
                        ),
                )
                .child(actions),
        );
    }

    v_flex()
        .w_full()
        .gap_3()
        .child(header)
        .child(list)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_ticket_deploy_actions(
    idx: usize,
    t: &Ticket,
    pr: &PullRequest,
    staged: bool,
    dashboard: &DashboardState,
    rules: &BTreeMap<String, DeployRule>,
    rel_state: &ReleaseViewState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    if !staged
        && let Some(err) = pr.staging_deploy_error.as_deref()
    {
        return div()
            .text_size(text_badge_size())
            .text_color(palette.danger.s700)
            .child(err.to_string())
            .into_any_element();
    }
    let Some(rule) = rules.get(&pr.repo) else {
        return div()
            .text_size(text_badge_size())
            .text_color(palette.text_muted)
            .child(
                pr.direct_deploy_error
                    .clone()
                    .unwrap_or_else(|| "이 레포 규칙이 없어요".to_string()),
            )
            .into_any_element();
    };

    let busy = rel_state.busy || live_release_of(dashboard, &t.gid).is_some();
    let versionable = rule.supports_version_bump();
    let current_ver = dashboard
        .meta
        .repo_versions
        .get(&pr.repo)
        .map(String::as_str);

    let mut buttons: Vec<AnyElement> = Vec::new();

    if !staged {
        let can_staging = rule.has_mode("staging")
            && rule
                .staging
                .as_ref()
                .is_some_and(|s| pr.base.as_deref() == Some(s.branch.as_str()));
        let can_preview =
            !can_staging && rule.has_mode("staging") && rule.preview_label.is_some();

        if can_staging || can_preview {
            let confirming = matches!(
                &rel_state.confirm_action,
                Some(ReleaseConfirmAction::TicketStaging { ticket_gid, pr_url })
                if ticket_gid == &t.gid && pr_url == &pr.url
            );
            let stg_branch = rule
                .staging
                .as_ref()
                .map(|s| s.branch.clone())
                .unwrap_or_default();
            let preview_label = rule.preview_label.clone().unwrap_or_default();
            if confirming {
                let chips: Vec<(String, PillTone, Option<IconName>)> = if can_staging {
                    vec![
                        (
                            format!("PR #{} → {stg_branch}", pr.number),
                            PillTone::Info,
                            None,
                        ),
                        ("5분 내 머지".to_string(), PillTone::Neutral, None),
                    ]
                } else {
                    vec![
                        (format!("PR #{}", pr.number), PillTone::Info, None),
                        (format!("라벨: {preview_label}"), PillTone::Neutral, None),
                        (
                            "이전 프리뷰 대체".to_string(),
                            PillTone::Warning,
                            Some(IconName::TriangleAlert),
                        ),
                    ]
                };
                let tgid = t.gid.clone();
                buttons.push(render_deploy_confirm_box(
                    "rel-stg-confirm",
                    idx,
                    &chips,
                    if can_staging { "staging 머지" } else { "프리뷰 배포" },
                    false,
                    rule,
                    None,
                    VersionBump::Patch,
                    busy,
                    palette,
                    |_, _, _| {},
                    move |_, this, cx| {
                        this.submit_deploy(
                            DeployRequest {
                                mode: "staging".to_string(),
                                ticket: Some(tgid.clone()),
                                repo: None,
                                pr_url: None,
                                bump: None,
                            },
                            cx,
                        );
                    },
                    cx,
                ));
            } else {
                let tgid = t.gid.clone();
                let pr_url = pr.url.clone();
                let label = if can_staging {
                    format!("{stg_branch} 머지")
                } else {
                    "프리뷰".to_string()
                };
                buttons.push(
                    Button::new(("rel-stg-ask", idx))
                        .secondary()
                        .disabled(busy)
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.release_state.confirm_action =
                                Some(ReleaseConfirmAction::TicketStaging {
                                    ticket_gid: tgid.clone(),
                                    pr_url: pr_url.clone(),
                                });
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }

        if rule.has_mode("direct") && pr.direct_deploy_error.is_none() {
            let asking_bump = match &rel_state.confirm_action {
                Some(ReleaseConfirmAction::TicketDirect {
                    ticket_gid,
                    pr_url,
                    bump,
                }) if ticket_gid == &t.gid && pr_url == &pr.url => Some(*bump),
                _ => None,
            };
            if let Some(bump) = asking_bump {
                let plain = pr.base.as_deref() == Some(rule.target.as_str())
                    && rule.version.as_deref().is_none_or(str::is_empty);
                let mut chips: Vec<(String, PillTone, Option<IconName>)> = vec![
                    (direct_flow_label(rule, pr, "direct"), PillTone::Info, None),
                    ("PR 1건".to_string(), PillTone::Neutral, None),
                ];
                if !plain {
                    chips.push(("cherry-pick".to_string(), PillTone::Neutral, None));
                }
                if rule.version.as_deref().is_some_and(|s| !s.is_empty())
                    || rule.prod.release.unwrap_or(false)
                {
                    chips.push(("버전 태그".to_string(), PillTone::Info, None));
                }
                chips.push((
                    "자동 롤백 없음".to_string(),
                    PillTone::Warning,
                    Some(IconName::TriangleAlert),
                ));
                let tgid_b = t.gid.clone();
                let pr_url_b = pr.url.clone();
                let tgid_c = t.gid.clone();
                buttons.push(render_deploy_confirm_box(
                    "rel-dir-confirm",
                    idx,
                    &chips,
                    "prod 배포",
                    versionable,
                    rule,
                    current_ver,
                    bump,
                    busy,
                    palette,
                    move |next_bump, this, cx| {
                        this.release_state.confirm_action =
                            Some(ReleaseConfirmAction::TicketDirect {
                                ticket_gid: tgid_b.clone(),
                                pr_url: pr_url_b.clone(),
                                bump: next_bump,
                            });
                        cx.notify();
                    },
                    move |chosen, this, cx| {
                        this.submit_deploy(
                            DeployRequest {
                                mode: "direct".to_string(),
                                ticket: Some(tgid_c.clone()),
                                repo: None,
                                pr_url: None,
                                bump: versionable.then_some(chosen),
                            },
                            cx,
                        );
                    },
                    cx,
                ));
            } else {
                let tgid = t.gid.clone();
                let pr_url = pr.url.clone();
                buttons.push(
                    Button::new(("rel-dir-ask", idx))
                        .primary()
                        .disabled(busy)
                        .label("prod 직행")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.release_state.confirm_action =
                                Some(ReleaseConfirmAction::TicketDirect {
                                    ticket_gid: tgid.clone(),
                                    pr_url: pr_url.clone(),
                                    bump: VersionBump::Patch,
                                });
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }
    }

    if staged && rule.has_mode("promote") {
        if pr.awaiting_milestone_round.unwrap_or(false) {
            return div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child("다음 마일스톤 PR 머지 대기")
                .into_any_element();
        }
        let asking_bump = match &rel_state.confirm_action {
            Some(ReleaseConfirmAction::TicketPromote {
                ticket_gid,
                pr_url,
                bump,
            }) if ticket_gid == &t.gid && pr_url == &pr.url => Some(*bump),
            _ => None,
        };
        if let Some(bump) = asking_bump {
            let mut chips: Vec<(String, PillTone, Option<IconName>)> = vec![
                (direct_flow_label(rule, pr, "promote"), PillTone::Info, None),
                (format!("PR #{}", pr.number), PillTone::Neutral, None),
                ("cherry-pick".to_string(), PillTone::Neutral, None),
            ];
            if rule.version.as_deref().is_some_and(|s| !s.is_empty())
                || rule.prod.release.unwrap_or(false)
            {
                chips.push(("버전 태그".to_string(), PillTone::Info, None));
            }
            chips.push((
                "자동 롤백 없음".to_string(),
                PillTone::Warning,
                Some(IconName::TriangleAlert),
            ));
            let tgid_b = t.gid.clone();
            let pr_url_b = pr.url.clone();
            let tgid_c = t.gid.clone();
            let pr_url_c = pr.url.clone();
            buttons.push(render_deploy_confirm_box(
                "rel-pro-confirm",
                idx,
                &chips,
                "prod 반영",
                versionable,
                rule,
                current_ver,
                bump,
                busy,
                palette,
                move |next_bump, this, cx| {
                    this.release_state.confirm_action =
                        Some(ReleaseConfirmAction::TicketPromote {
                            ticket_gid: tgid_b.clone(),
                            pr_url: pr_url_b.clone(),
                            bump: next_bump,
                        });
                    cx.notify();
                },
                move |chosen, this, cx| {
                    this.submit_deploy(
                        DeployRequest {
                            mode: "promote".to_string(),
                            ticket: Some(tgid_c.clone()),
                            repo: None,
                            pr_url: Some(pr_url_c.clone()),
                            bump: versionable.then_some(chosen),
                        },
                        cx,
                    );
                },
                cx,
            ));
        } else {
            let tgid = t.gid.clone();
            let pr_url = pr.url.clone();
            buttons.push(
                Button::new(("rel-pro-ask", idx))
                    .primary()
                    .disabled(busy)
                    .label("prod 반영")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.release_state.confirm_action =
                            Some(ReleaseConfirmAction::TicketPromote {
                                ticket_gid: tgid.clone(),
                                pr_url: pr_url.clone(),
                                bump: VersionBump::Patch,
                            });
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
    }

    if buttons.is_empty() {
        return div()
            .text_size(text_badge_size())
            .text_color(palette.text_muted)
            .child(
                pr.direct_deploy_error
                    .clone()
                    .unwrap_or_else(|| "이 레포 규칙에 없는 방식".to_string()),
            )
            .into_any_element();
    }

    let mut row = h_flex().flex_wrap().items_start().gap_2();
    for b in buttons {
        row = row.child(b);
    }
    row.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_repo_rules_section(
    dashboard: &DashboardState,
    rules: &BTreeMap<String, DeployRule>,
    modes: &HashMap<String, String>,
    release_at: &str,
    rel_state: &ReleaseViewState,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let mut grid = h_flex().w_full().flex_wrap().items_stretch().gap_3();

    for (idx, (name, r)) in rules.iter().enumerate() {
        let chain = r.branch_flow();
        let mut header_badges = h_flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .mr_1()
                    .text_sm()
                    .font_bold()
                    .text_color(palette.text_main)
                    .child(name.clone()),
            );
        if chain.len() > 1 {
            header_badges = header_badges.child(pill_badge(
                chain.join(" → "),
                PillTone::Neutral,
                &palette,
                None,
            ));
        }
        if r.train {
            header_badges = header_badges.child(pill_badge(
                format!("평일 {release_at}"),
                PillTone::Info,
                &palette,
                None,
            ));
        }
        if r.prod.release.unwrap_or(false) {
            header_badges =
                header_badges.child(pill_badge("GitHub Release", PillTone::Primary, &palette, None));
        }
        if r.version.as_deref().is_some_and(|s| !s.is_empty()) {
            header_badges =
                header_badges.child(pill_badge("버전 태그", PillTone::Primary, &palette, None));
        }
        if !r.merge.is_empty() {
            header_badges = header_badges.child(pill_badge(
                r.merge.clone(),
                PillTone::Neutral,
                &palette,
                None,
            ));
        }

        let mut chain_row = h_flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .text_size(text_badge_size())
            .text_color(palette.text_muted);
        for (b_idx, branch) in chain.iter().enumerate() {
            if b_idx > 0 {
                chain_row = chain_row.child("→");
            }
            chain_row = chain_row.child(
                div()
                    .rounded_md()
                    .bg(palette.grey.s100)
                    .px_1p5()
                    .py_0p5()
                    .font_family(theme.typography.mono_family.clone())
                    .font_semibold()
                    .text_color(palette.text_main)
                    .child(branch.clone()),
            );
            if *branch == r.prod.branch {
                chain_row = chain_row.child("(prod)");
            } else if r.staging.as_ref().is_some_and(|s| s.branch == *branch) {
                chain_row = chain_row.child("(테스트)");
            }
        }
        if r.staging.is_none()
            && let Some(pl) = r.preview_label.as_deref().filter(|s| !s.is_empty())
        {
            chain_row = chain_row.child(format!("· 테스트: PR 라벨 {pl}"));
        }

        let mut mode_badges = h_flex().flex_wrap().gap_1();
        for m in &r.modes {
            let label = modes.get(m).cloned().unwrap_or_else(|| m.clone());
            mode_badges = mode_badges.child(pill_badge(label, PillTone::Success, &palette, None));
        }

        let all_btn = render_all_deploy_button(
            "rule-all-ask",
            "rule-all-confirm",
            idx,
            name,
            r,
            dashboard,
            rel_state,
            &palette,
            cx,
        );

        let rule_menu_ctx = ReleaseRowMenuContext {
            deploy_actions: if r.has_mode("all") && r.staging.is_some() {
                vec![ReleaseDeployMenuAction::All {
                    repo: name.clone(),
                    source: "rule-all-ask",
                }]
            } else {
                Vec::new()
            },
            deploy_busy: is_repo_all_deploy_busy(dashboard, rel_state, name),
            diff_url: repo_diff_compare_url(dashboard, name),
            pr_url: None,
            pr_label: None,
            commit_url: None,
            commit_sha: dashboard
                .staging_diffs
                .iter()
                .find(|d| d.repo == *name)
                .and_then(|d| d.staging_head.clone()),
        };

        let mut card = v_flex()
            .w(rems(22.0))
            .flex_grow(1.0)
            .max_w(rems(34.0))
            .gap_2p5()
            .rounded_xl()
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .px_5()
            .py_4()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    this.open_context_menu(
                        ev.position,
                        build_release_row_menu_items(&rule_menu_ctx),
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .child(header_badges)
            .child(chain_row)
            .child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child(format!("반영 확인: {}", r.verify_text())),
            )
            .child(mode_badges)
            .when_some(r.note.clone().filter(|s| !s.is_empty()), |c, note| {
                c.child(
                    div()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child(note),
                )
            });

        if let Some(stg) = &r.staging
            && r.has_mode("all")
        {
            card = card.child(
                h_flex()
                    .mt_auto()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .pt_1()
                    .child(
                        div()
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .child(format!("{} 대기 PR {}", stg.branch, staged_count(dashboard, name))),
                    )
                    .when_some(all_btn, |row, b| row.child(b)),
            );
        }

        grid = grid.child(card);
    }

    v_flex()
        .w_full()
        .gap_3()
        .child(
            div()
                .text_base()
                .font_bold()
                .text_color(palette.text_main)
                .child("레포별 규칙"),
        )
        .child(grid)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_train_section(
    dashboard: &DashboardState,
    train_repos: &[String],
    train_flows: &[String],
    release_at: &str,
    hold: bool,
    rel_state: &ReleaseViewState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let total_train_staged: usize = train_repos
        .iter()
        .map(|name| staged_count(dashboard, name))
        .sum();
    let approving_count = dashboard
        .tickets
        .iter()
        .filter(|t| t.stage == "approving")
        .count();
    let confirming_hold = match rel_state.confirm_action {
        Some(ReleaseConfirmAction::ToggleHold(next)) if next != hold => Some(next),
        _ => None,
    };

    let mut header_left = h_flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_base()
                .font_bold()
                .text_color(palette.text_main)
                .child("평일 자동 배포"),
        );
    if train_repos.is_empty() {
        header_left = header_left.child(pill_badge(
            "대상 레포 없음",
            PillTone::Neutral,
            palette,
            None,
        ));
    } else {
        for flow in train_flows {
            header_left = header_left.child(pill_badge(flow.clone(), PillTone::Neutral, palette, None));
        }
        header_left = header_left
            .child(pill_badge(
                format!("평일 {release_at}"),
                PillTone::Info,
                palette,
                None,
            ))
            .child(pill_badge(
                "미승인 커밋 시 중단",
                PillTone::Warning,
                palette,
                Some(IconName::TriangleAlert),
            ));
        for repo in train_repos {
            header_left =
                header_left.child(pill_badge(repo.clone(), PillTone::Neutral, palette, None));
        }
    }

    let hold_switch = toggle_switch_disabled(
        "release-hold-switch",
        hold,
        rel_state.busy,
        if hold { "배포 보류 중" } else { "배포 보류" },
        palette,
        cx.listener(move |this, _, _, cx| {
            this.release_state.confirm_action = match this.release_state.confirm_action {
                Some(ReleaseConfirmAction::ToggleHold(_)) => None,
                _ => Some(ReleaseConfirmAction::ToggleHold(!hold)),
            };
            cx.notify();
        }),
    );

    let confirm_bar = confirming_hold.map(|next_hold| {
        let mut chips: Vec<(String, PillTone, Option<IconName>)> = train_flows
            .iter()
            .map(|f| (f.clone(), PillTone::Neutral, None))
            .collect();
        if !train_repos.is_empty() {
            chips.push((format!("평일 {release_at}"), PillTone::Info, None));
        }
        chips.push(if next_hold {
            (
                "자동 배포 보류".to_string(),
                PillTone::Warning,
                Some(IconName::TriangleAlert),
            )
        } else {
            ("자동 배포 재개".to_string(), PillTone::Success, None)
        });
        h_flex()
            .w_full()
            .flex_wrap()
            .justify_between()
            .items_center()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(palette.primary_scale.s200)
            .bg(palette.primary_scale.s50)
            .px_3p5()
            .py_2p5()
            .child(div().flex_1().min_w_0().child(render_impact_chips(&chips, palette)))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("release-hold-confirm")
                            .primary()
                            .disabled(rel_state.busy)
                            .label(if next_hold { "보류" } else { "보류 해제" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_release_hold(next_hold, cx);
                            })),
                    )
                    .child(
                        Button::new("release-hold-cancel")
                            .secondary()
                            .label("취소")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.release_state.confirm_action = None;
                                cx.notify();
                            })),
                    ),
            )
    });

    v_flex()
        .w_full()
        .gap_3()
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .justify_between()
                .items_center()
                .gap_2()
                .child(header_left)
                .child(hold_switch),
        )
        .when_some(confirm_bar, |col, bar| col.child(bar))
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_stretch()
                .gap_3()
                .child(
                    v_flex()
                        .w(rems(18.0))
                        .flex_grow(1.0)
                        .gap_1()
                        .rounded_xl()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .px_5()
                        .py_4()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .font_medium()
                                .text_color(palette.text_muted)
                                .child("다음 배포"),
                        )
                        .child(
                            div()
                                .text_xl()
                                .font_bold()
                                .text_color(if hold {
                                    palette.text_muted
                                } else {
                                    palette.text_main
                                })
                                .child(format_next_release_time(&dashboard.meta.next_release_at)),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(if hold {
                                    "보류 중 · 해제 시 재개".to_string()
                                } else {
                                    format!("{release_at} 기준 5분 주기 실행")
                                }),
                        ),
                )
                .child(
                    v_flex()
                        .w(rems(18.0))
                        .flex_grow(1.0)
                        .gap_1()
                        .rounded_xl()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .px_5()
                        .py_4()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .font_medium()
                                .text_color(palette.text_muted)
                                .child("자동 배포 레포의 staging 대기 PR"),
                        )
                        .child(
                            div()
                                .text_xl()
                                .font_bold()
                                .text_color(palette.primary)
                                .child(total_train_staged.to_string()),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(format!("머지 진행 중 {approving_count} · 진행·대기 PR 포함")),
                        ),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_history_section(
    dashboard: &DashboardState,
    history: &[&Release],
    rules: &BTreeMap<String, DeployRule>,
    modes: &HashMap<String, String>,
    rel_state: &ReleaseViewState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let header = div()
        .text_base()
        .font_bold()
        .text_color(palette.text_main)
        .child("배포 이력");

    if history.is_empty() {
        return v_flex()
            .w_full()
            .gap_3()
            .child(header)
            .child(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_5()
                    .text_center()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("아직 배포 이력이 없어요."),
            )
            .into_any_element();
    }

    let mut list = v_flex()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden();

    for (idx, r) in history.iter().enumerate() {
        let prs = parse_release_prs(r.prs_json.as_deref());
        let (st_label, st_tone) = release_status_meta(&r.status);
        let rel_bump = release_bump(r);
        let show_bump = rel_bump.is_some_and(|b| {
            b != VersionBump::Patch
                || rules
                    .get(&r.repo)
                    .is_some_and(DeployRule::supports_version_bump)
                || r.version.as_deref().is_some_and(|s| !s.is_empty())
        });
        let mode_label = r
            .mode
            .as_deref()
            .map(|m| modes.get(m).map(String::as_str).unwrap_or(m))
            .unwrap_or("평일 자동");
        let version_suffix = r
            .version
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|v| format!(" v{v}"))
            .unwrap_or_default();
        let finished_ago = r
            .finished_at
            .as_deref()
            .map(format_relative_time)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "-".to_string());

        let mut pr_links = h_flex().flex_wrap().items_center().gap_1p5();
        for (p_idx, p) in prs.iter().enumerate() {
            let url = p.url.clone();
            pr_links = pr_links.child(
                div()
                    .id(("hist-pr-link", idx * 100 + p_idx))
                    .cursor_pointer()
                    .text_size(text_badge_size())
                    .text_color(palette.primary)
                    .on_click(move |_, _, cx| {
                        cx.open_url(&url);
                    })
                    .child(format!("#{}", p.number)),
            );
        }

        let rel_pr_url = r
            .release_pr_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let first_pr = prs
            .iter()
            .find(|p| !p.url.trim().is_empty());
        let hist_menu_ctx = ReleaseRowMenuContext {
            deploy_actions: if rules
                .get(&r.repo)
                .is_some_and(|rule| rule.has_mode("all") && rule.staging.is_some())
            {
                vec![ReleaseDeployMenuAction::All {
                    repo: r.repo.clone(),
                    source: "hist-all-ask",
                }]
            } else {
                Vec::new()
            },
            deploy_busy: is_repo_all_deploy_busy(dashboard, rel_state, &r.repo),
            diff_url: repo_diff_compare_url(dashboard, &r.repo),
            pr_url: rel_pr_url
                .clone()
                .or_else(|| first_pr.map(|p| p.url.trim().to_string())),
            pr_label: if rel_pr_url.is_some() {
                Some("배포 PR 브라우저에서 열기".to_string())
            } else {
                first_pr.map(|p| format!("PR #{} 브라우저에서 열기", p.number))
            },
            commit_url: None,
            commit_sha: r.merge_sha.clone(),
        };

        list = list.child(
            v_flex()
                .w_full()
                .gap_1()
                .px_4()
                .py_3()
                .when(idx > 0, |row| row.border_t_1().border_color(palette.border))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        this.open_context_menu(
                            ev.position,
                            build_release_row_menu_items(&hist_menu_ctx),
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_muted)
                                        .child(r.day.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(text_secondary_size())
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child(format!("{mode_label}{version_suffix}")),
                                )
                                .when(show_bump, |row| {
                                    if let Some(b) = rel_bump {
                                        row.child(pill_badge(
                                            b.as_str(),
                                            tone_to_pill(bump_tone(b)),
                                            palette,
                                            None,
                                        ))
                                    } else {
                                        row
                                    }
                                })
                                .child(pill_badge(
                                    if r.repo.is_empty() {
                                        "-".to_string()
                                    } else {
                                        r.repo.clone()
                                    },
                                    PillTone::Neutral,
                                    palette,
                                    None,
                                ))
                                .child(pill_badge(
                                    st_label,
                                    tone_to_pill(st_tone),
                                    palette,
                                    None,
                                ))
                                .child(pr_links)
                                .when_some(r.release_pr_url.clone(), |row, url| {
                                    let num = url.rsplit('/').next().unwrap_or("PR").to_string();
                                    row.child(
                                        div()
                                            .id(("hist-rel-pr", idx))
                                            .cursor_pointer()
                                            .text_size(text_badge_size())
                                            .text_color(palette.primary)
                                            .on_click(move |_, _, cx| {
                                                cx.open_url(&url);
                                            })
                                            .child(format!("배포 PR #{num}")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(finished_ago),
                        ),
                )
                .when_some(r.reason.clone().filter(|s| !s.trim().is_empty()), |row, reason| {
                    row.child(
                        div()
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .child(reason),
                    )
                }),
        );
    }

    let hist_all_confirm = render_section_all_confirm_box(
        "hist-all-ask",
        "hist-all-confirm",
        dashboard,
        rules,
        rel_state,
        palette,
        cx,
    );

    v_flex()
        .w_full()
        .gap_3()
        .child(header)
        .when_some(hist_all_confirm, |col, el| col.child(el))
        .child(list)
        .into_any_element()
}

fn render_loading_or_error(
    shell: &DesktopShell,
    header: impl IntoElement,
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
            "배포 상태를 불러오는 중이에요…".to_string(),
            "활성 서버에 연결되면 배포 현황이 표시돼요.".to_string(),
            false,
        ),
    };

    v_flex()
        .flex_1()
        .min_h_0()
        .p_6()
        .gap_4()
        .child(header)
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

    #[test]
    fn diff_table_min_width_covers_all_columns_gaps_and_padding() {
        let columns = DIFF_COL_REPO_REMS
            + DIFF_COL_STATUS_REMS
            + DIFF_COL_SUMMARY_MIN_REMS
            + DIFF_COL_DETAIL_REMS
            + DIFF_COL_DEPLOY_REMS;
        let expected = columns + DIFF_ROW_GAP_REMS * 4.0 + DIFF_ROW_PX_REMS * 2.0;
        assert!((DIFF_TABLE_MIN_WIDTH_REMS - expected).abs() < f32::EPSILON);
        assert!((DIFF_TABLE_MIN_WIDTH_REMS - 61.75).abs() < f32::EPSILON);
    }

    #[test]
    fn diff_notes_and_items_start_collapsed_and_toggle_independently() {
        let mut state = ReleaseViewState::default();
        assert!(!state.is_note_expanded("tp"));
        assert!(!state.expanded_diff_items.contains("tp"));

        state.toggle_note("tp");
        assert!(state.is_note_expanded("tp"));
        assert!(!state.expanded_diff_items.contains("tp"));

        state.toggle_items("tp");
        assert!(state.is_note_expanded("tp"));
        assert!(state.expanded_diff_items.contains("tp"));

        state.toggle_note("tp");
        assert!(!state.is_note_expanded("tp"));
        assert!(state.expanded_diff_items.contains("tp"));

        state.toggle_hotfixes("tp");
        assert!(state.expanded_diff_hotfixes.contains("tp"));

        state.reset_for_profile_switch();
        assert!(!state.is_note_expanded("tp"));
        assert!(!state.expanded_diff_items.contains("tp"));
        assert!(!state.expanded_diff_hotfixes.contains("tp"));
    }
}
