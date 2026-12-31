use crate::settings_view::{
    render_agent_accounts_card, render_asana_connect_card, render_github_connect_card,
    section_card, setting_row,
};
use crate::shell::{DesktopShell, DirectNavRoute};
use crate::theme::TpTheme;
use crate::ui::{PillTone, format_relative_time, pill_badge, text_secondary_size};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Disableable as _, IconName, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    div, prelude::FluentBuilder as _, rems,
};
use tp_core::{DEFAULT_OWNER_NAME, ServerProfile, ServerUpdateInfo};

pub fn render_start_view(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let st = &shell.global_settings_state;

    let asana_ok = st.asana.as_ref().map(|a| a.is_ready());
    let github_ok = st.github.as_ref().map(|g| g.connected);
    let agents_ok = st
        .accounts
        .as_ref()
        .map(|a| a.tools.values().any(|t| t.logged_in));
    let owner_ok = st
        .config
        .as_ref()
        .map(|c| c.config.global.owner_name != DEFAULT_OWNER_NAME && !c.config.global.owner_name.trim().is_empty());
    let projects_count = shell.chat_state.projects.len();
    let project_ok = Some(projects_count > 0);

    let steps: [(&str, Option<bool>); 5] = [
        ("1. Asana 연결", asana_ok),
        ("2. GitHub 연결", github_ok),
        ("3. 에이전트 로그인", agents_ok),
        ("4. 사용자 이름", owner_ok),
        ("5. 첫 프로젝트 추가", project_ok),
    ];
    let all_done = steps.iter().all(|(_, ok)| *ok == Some(true));

    v_flex()
        .id("start-view-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .p_6()
        .child(
            v_flex()
                .w_full()
                .max_w(rems(48.))
                .mx_auto()
                .gap_5()
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_xl()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("시작하기"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(palette.text_muted)
                                .child("toothpaste(치약)를 처음 쓰는 순서예요. 아래 다섯 단계를 마치면 티켓을 받아 에이전트가 일하기 시작해요."),
                        ),
                )
                .child(
                    v_flex()
                        .gap_2()
                        .rounded_xl()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .p_5()
                        .children(steps.into_iter().map(|(label, status)| {
                            let (badge_txt, tone) = match status {
                                None => ("확인 중", PillTone::Neutral),
                                Some(true) => ("완료", PillTone::Success),
                                Some(false) => ("남음", PillTone::Warning),
                            };
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child(label),
                                )
                                .child(pill_badge(badge_txt, tone, palette, None))
                        })),
                )
                .child(render_asana_connect_card(shell, theme, cx))
                .child(render_github_connect_card(shell, theme, cx))
                .child(render_agent_accounts_card(shell, theme, false, cx))
                .child(
                    section_card(
                        "사용자 이름",
                        Some("에이전트가 질문하거나 보고할 때 이 이름으로 불러요.".to_string()),
                        None,
                        palette,
                    )
                    .child(setting_row(
                        "이름",
                        None,
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().flex_1().child(Input::new(&st.inputs.start_owner_name)))
                                    .child(
                                        Button::new("start-save-owner")
                                            .primary()
                                            .loading(st.start_name_saving)
                                            .label("저장")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_start_owner_name(cx);
                                            })),
                                    ),
                            )
                            .when_some(st.start_name_error.clone(), |col, err| {
                                col.child(
                                    div()
                                        .text_size(text_secondary_size())
                                        .text_color(palette.danger.s700)
                                        .child(err),
                                )
                            })
                            .into_any_element(),
                        palette,
                    )),
                )
                .child(
                    section_card(
                        "첫 프로젝트 추가",
                        Some("GitHub 레포와 티켓 출처(Asana, GitHub 이슈, Notion)를 연결하세요.".to_string()),
                        profile.map(|_| {
                            Button::new("start-open-onboard-modal")
                                .primary()
                                .icon(IconName::Plus)
                                .label("프로젝트 추가")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_onboard_modal(window, cx);
                                }))
                                .into_any_element()
                        }),
                        palette,
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(palette.text_muted)
                            .child(if projects_count > 0 {
                                format!("프로젝트 {projects_count}개가 있어요.")
                            } else {
                                "아직 등록된 프로젝트가 없어요.".to_string()
                            }),
                    ),
                )
                .when(all_done, |col| {
                    col.child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .rounded_xl()
                            .border_1()
                            .border_color(palette.success.s200)
                            .bg(palette.success.s50)
                            .p_4()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(palette.success.s700)
                                    .child("준비가 끝났어요. 보드에서 티켓을 확인하세요."),
                            )
                            .child(
                                Button::new("start-go-board")
                                    .primary()
                                    .label("보드로 가기")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_route(
                                            DirectNavRoute::Board {
                                                ticket_key: None,
                                                ticket_gid: None,
                                                project_id: None,
                                            },
                                            cx,
                                        );
                                    })),
                            ),
                    )
                }),
        )
        .into_any_element()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ServerUpdateDisplayState {
    docker_state: String,
    docker_running: bool,
    running: bool,
    done_ok: bool,
    show_check_now: bool,
    show_docker_message: bool,
    show_action_section: bool,
    show_release_notes: bool,
    heading: String,
    badge_label: &'static str,
}

fn compute_server_update_display_state(
    info: &ServerUpdateInfo,
    server_update_job_id: Option<&str>,
    server_update_starting: bool,
    server_update_since: Option<u64>,
    server_update_result: Option<&str>,
) -> ServerUpdateDisplayState {
    let docker_state = info
        .docker_update
        .as_ref()
        .and_then(|d| d.state.as_deref())
        .unwrap_or("")
        .to_string();
    let docker_running = server_update_job_id.is_some()
        || matches!(docker_state.as_str(), "queued" | "pulling" | "switching");
    let running = server_update_starting
        || docker_running
        || (server_update_since.is_some() && server_update_result.is_none());
    let done_ok = server_update_result == Some("ok");
    let heading = if done_ok {
        "서버 업데이트를 완료했어요".to_string()
    } else if info.available {
        format!(
            "{} → {}",
            info.current,
            info.latest.as_deref().unwrap_or("새 버전")
        )
    } else {
        "서버가 최신 버전이에요".to_string()
    };
    let badge_label = if done_ok {
        "완료"
    } else if running {
        "진행 중"
    } else if info.available {
        "새 버전"
    } else {
        "최신"
    };
    let has_docker_message = info
        .docker_update
        .as_ref()
        .and_then(|d| d.message.as_deref())
        .is_some_and(|m| !m.is_empty());
    let stale_docker_done = docker_state == "done" && !done_ok;
    let show_docker_message = has_docker_message && !stale_docker_done;
    let show_check_now = !running;
    let show_action_section = info.available && !done_ok;
    let show_release_notes = info.available && !info.notes.is_empty() && !done_ok;

    ServerUpdateDisplayState {
        docker_state,
        docker_running,
        running,
        done_ok,
        show_check_now,
        show_docker_message,
        show_action_section,
        show_release_notes,
        heading,
        badge_label,
    }
}

pub fn render_server_update_card(
    shell: &DesktopShell,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let st = &shell.global_settings_state;

    let Some(info) = &st.server_update else {
        return v_flex()
            .gap_2()
            .rounded_xl()
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .p_5()
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .text_color(palette.text_main)
                    .child(if let Some(err) = &st.server_update_error {
                        format!("서버 업데이트 상태를 불러오지 못했어요: {err}")
                    } else {
                        "서버 업데이트 상태를 불러오는 중…".to_string()
                    }),
            )
            .child(
                h_flex().child(
                    Button::new("srv-upd-reload")
                        .secondary()
                        .icon(IconName::RefreshCw)
                        .loading(st.server_update_loading)
                        .label("다시 불러오기")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.load_server_update(cx);
                        })),
                ),
            )
            .into_any_element();
    };

    let view_state = compute_server_update_display_state(
        info,
        st.server_update_job_id.as_deref(),
        st.server_update_starting,
        st.server_update_since,
        st.server_update_result.as_deref(),
    );
    let docker_state = view_state.docker_state.as_str();
    let docker_running = view_state.docker_running;
    let running = view_state.running;
    let done_ok = view_state.done_ok;
    let heading = view_state.heading;

    let checked_text = info
        .checked_at
        .as_deref()
        .map(format_relative_time)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "아직 없음".to_string());

    let mut card = v_flex()
        .gap_3()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_5()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_3()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_base()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child(heading),
                        )
                        .child(pill_badge(
                            view_state.badge_label,
                            if done_ok {
                                PillTone::Success
                            } else if running || info.available {
                                PillTone::Info
                            } else {
                                PillTone::Neutral
                            },
                            palette,
                            None,
                        )),
                )
                .when(view_state.show_check_now, |row| {
                    row.child(
                        Button::new("srv-upd-check-now")
                            .secondary()
                            .icon(IconName::RefreshCw)
                            .loading(st.server_update_checking)
                            .label("지금 확인")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.check_server_update_now(cx);
                            })),
                    )
                }),
        )
        .child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child(format!(
                    "지금 버전 {} · 최신 릴리즈 {} · 마지막 확인 {checked_text}",
                    info.current,
                    info.latest.as_deref().unwrap_or("없음")
                )),
        );

    if let Some(err) = &st.server_update_error {
        card = card.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(err.clone()),
        );
    }

    if view_state.show_docker_message
        && let Some(du) = &info.docker_update
        && let Some(msg) = &du.message
        && !msg.is_empty()
    {
        card = card.child(
            div()
                .text_size(text_secondary_size())
                .text_color(if docker_state == "failed" {
                    palette.danger.s700
                } else {
                    palette.text_main
                })
                .child(msg.clone()),
        );
    }

    if view_state.show_action_section {
        if let Some(cmd) = &info.command {
            card = card.child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_main)
                            .child("호스트에서 Docker 업데이트 관리자를 설치하면 화면에서 바로 업데이트할 수 있어요:"),
                    )
                    .child(
                        div()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.grey.s50)
                            .p_3()
                            .font_family(theme.typography.mono_family.clone())
                            .text_xs()
                            .text_color(palette.text_main)
                            .child(cmd.clone()),
                    ),
            );
        } else if let Some(blocked) = &info.blocked
            && !docker_running
        {
            card = card.child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.warning.s700)
                    .child(format!("업데이트할 수 없어요: {blocked}")),
            );
        } else {
            card = card.child(
                h_flex().child(
                    Button::new("srv-upd-start")
                        .primary()
                        .loading(running)
                        .disabled(running)
                        .label("서버 업데이트 실행")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.start_server_update_action(cx);
                        })),
                ),
            );
        }
    }

    if !st.server_update_log.is_empty() {
        card = card.child(
            v_flex()
                .gap_1()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .p_3()
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("진행 기록 (update.log)"),
                )
                .child(
                    div()
                        .font_family(theme.typography.mono_family.clone())
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(st.server_update_log.join("\n")),
                ),
        );
    }

    if view_state.show_release_notes {
        card = card.child(
            v_flex()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .p_3()
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("릴리즈 노트"),
                )
                .children(info.notes.iter().map(|n| {
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(n.tag.clone()),
                        )
                        .children(n.items.iter().map(|it| {
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(format!("• {it}"))
                        }))
                })),
        );
    }

    card.into_any_element()
}

pub fn render_server_update_view(
    shell: &DesktopShell,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    v_flex()
        .id("server-update-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .p_6()
        .child(
            v_flex()
                .w_full()
                .max_w(rems(48.))
                .mx_auto()
                .gap_4()
                .child(
                    div()
                        .text_xl()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("서버 업데이트"),
                )
                .child(render_server_update_card(shell, theme, cx)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tp_core::{DockerUpdateState, UpdateReleaseNote};

    fn sample_info(available: bool, docker_state: Option<&str>, docker_message: Option<&str>) -> ServerUpdateInfo {
        ServerUpdateInfo {
            current: "v0.15.0".to_string(),
            latest: Some("v0.16.0".to_string()),
            checked_at: None,
            blocked: None,
            available,
            command: None,
            notes: vec![UpdateReleaseNote {
                tag: "v0.16.0".to_string(),
                items: vec!["fix bug".to_string()],
            }],
            log: None,
            docker_update: docker_state.map(|s| DockerUpdateState {
                id: Some("job-prev".to_string()),
                tag: Some("v0.15.0".to_string()),
                state: Some(s.to_string()),
                message: docker_message.map(str::to_string),
            }),
        }
    }

    #[test]
    fn stale_docker_done_with_new_release_shows_update_ui() {
        let info = sample_info(true, Some("done"), Some("v0.15.0 업데이트를 완료했어요"));
        let state = compute_server_update_display_state(&info, None, false, None, None);
        assert!(!state.done_ok);
        assert!(!state.running);
        assert_eq!(state.heading, "v0.15.0 → v0.16.0");
        assert_eq!(state.badge_label, "새 버전");
        assert!(state.show_check_now);
        assert!(!state.show_docker_message);
        assert!(state.show_action_section);
        assert!(state.show_release_notes);
    }

    #[test]
    fn stale_docker_done_when_up_to_date_keeps_check_now_visible() {
        let info = sample_info(false, Some("done"), Some("v0.15.0 업데이트를 완료했어요"));
        let state = compute_server_update_display_state(&info, None, false, None, None);
        assert!(!state.done_ok);
        assert!(!state.running);
        assert_eq!(state.heading, "서버가 최신 버전이에요");
        assert_eq!(state.badge_label, "최신");
        assert!(state.show_check_now);
        assert!(!state.show_docker_message);
        assert!(!state.show_action_section);
        assert!(!state.show_release_notes);
    }

    #[test]
    fn session_docker_done_shows_completed_state() {
        let info = sample_info(false, Some("done"), Some("v0.16.0 업데이트를 완료했어요"));
        let state = compute_server_update_display_state(&info, None, false, None, Some("ok"));
        assert!(state.done_ok);
        assert!(!state.running);
        assert_eq!(state.heading, "서버 업데이트를 완료했어요");
        assert_eq!(state.badge_label, "완료");
        assert!(state.show_check_now);
        assert!(state.show_docker_message);
        assert!(!state.show_action_section);
        assert!(!state.show_release_notes);
    }

    #[test]
    fn docker_failed_and_running_states_keep_expected_controls() {
        let failed_info = sample_info(true, Some("failed"), Some("이미지를 받지 못했어요"));
        let failed = compute_server_update_display_state(&failed_info, None, false, None, Some("fail"));
        assert!(!failed.done_ok);
        assert!(!failed.running);
        assert!(failed.show_check_now);
        assert!(failed.show_docker_message);
        assert!(failed.show_action_section);

        let running_info = sample_info(true, Some("pulling"), Some("v0.16.0 이미지를 받는 중이에요"));
        let running = compute_server_update_display_state(&running_info, Some("job-new"), false, None, None);
        assert!(running.running);
        assert!(running.docker_running);
        assert!(!running.show_check_now);
        assert!(running.show_docker_message);
    }
}
