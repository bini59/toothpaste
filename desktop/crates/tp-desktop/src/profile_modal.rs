use crate::context_menu::{TextInputTarget, with_text_input_context_menu};
use crate::shell::DesktopShell;
use crate::theme::{PROFILE_COLOR_ORDER, TpTheme, profile_color_tokens};
use crate::ui::{PillTone, pill_badge, text_secondary_size};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, hsla,
    prelude::FluentBuilder as _, px, rems,
};
use tokio::task::AbortHandle;
use tp_core::{
    CapabilityReport, CompatibilityStatus, DeviceLoginStart, EvaluateCapabilitiesOptions,
    ProfileColor, RequestSeq, RequestSlot, RequestToken, ServerMeta, ServerProfile,
    evaluate_server_capabilities, is_loopback_url, normalize_profile_url,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileModalMode {
    Add,
    Edit(Box<ServerProfile>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeState {
    Idle,
    Checking,
    Ok {
        url: String,
        meta: ServerMeta,
        local_no_auth: bool,
    },
    Legacy {
        url: String,
        local_no_auth: bool,
    },
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceFlowState {
    Idle,
    Starting,
    Waiting {
        device: DeviceLoginStart,
        base_url: String,
        copied: bool,
    },
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbeRequestMeta {
    pub save_after: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModalProbeStart {
    pub normalized_url: String,
    pub token: RequestToken,
    pub existing_token: Option<String>,
}

#[derive(Debug)]
pub struct ProfileModalState {
    pub instance_id: u64,
    pub mode: ProfileModalMode,
    pub url: String,
    pub name: String,
    pub color: ProfileColor,
    pub token: String,
    pub token_url: String,
    pub token_modified: bool,
    pub token_load_error: Option<String>,
    pub login: Option<String>,
    pub probe: ProbeState,
    pub device: DeviceFlowState,
    pub save_error: Option<String>,
    pub confirm_delete: bool,
    pub probe_slot: RequestSlot<ProbeRequestMeta>,
    pub device_req: RequestSeq,
    pub poll_abort: Option<AbortHandle>,
}

impl Drop for ProfileModalState {
    fn drop(&mut self) {
        self.abort_polling();
    }
}

impl ProfileModalState {
    pub fn new_add(instance_id: u64) -> Self {
        Self {
            instance_id,
            mode: ProfileModalMode::Add,
            url: String::new(),
            name: String::new(),
            color: ProfileColor::Info,
            token: String::new(),
            token_url: String::new(),
            token_modified: false,
            token_load_error: None,
            login: None,
            probe: ProbeState::Idle,
            device: DeviceFlowState::Idle,
            save_error: None,
            confirm_delete: false,
            probe_slot: RequestSlot::new(),
            device_req: RequestSeq::new(),
            poll_abort: None,
        }
    }

    pub fn new_edit(
        instance_id: u64,
        profile: ServerProfile,
        token_result: Result<Option<String>, String>,
    ) -> Self {
        let (token_str, token_load_error) = match token_result {
            Ok(Some(t)) => (t, None),
            Ok(None) => (String::new(), None),
            Err(err) => (String::new(), Some(err)),
        };
        let token_url = if token_str.is_empty() {
            String::new()
        } else {
            profile.url.clone()
        };
        let probe = if let Some(meta) = &profile.meta {
            ProbeState::Ok {
                url: profile.url.clone(),
                meta: meta.clone(),
                local_no_auth: profile.is_loopback() && token_str.is_empty(),
            }
        } else if profile.meta_legacy {
            ProbeState::Legacy {
                url: profile.url.clone(),
                local_no_auth: profile.is_loopback() && token_str.is_empty(),
            }
        } else {
            ProbeState::Idle
        };
        Self {
            instance_id,
            url: profile.url.clone(),
            name: profile.name.clone(),
            color: profile.color,
            login: profile.login.clone(),
            mode: ProfileModalMode::Edit(Box::new(profile)),
            token: token_str,
            token_url,
            token_modified: false,
            token_load_error,
            probe,
            device: DeviceFlowState::Idle,
            save_error: None,
            confirm_delete: false,
            probe_slot: RequestSlot::new(),
            device_req: RequestSeq::new(),
            poll_abort: None,
        }
    }

    pub fn is_saving(&self) -> bool {
        self.probe_slot.in_flight().is_some_and(|m| m.save_after)
    }

    pub fn editing_profile(&self) -> Option<&ServerProfile> {
        match &self.mode {
            ProfileModalMode::Edit(p) => Some(p.as_ref()),
            ProfileModalMode::Add => None,
        }
    }

    pub fn abort_polling(&mut self) {
        if let Some(handle) = self.poll_abort.take() {
            handle.abort();
        }
    }

    pub fn on_url_changed(&mut self, next_url: &str) {
        if self.url == next_url {
            return;
        }
        self.url = next_url.to_string();
        self.save_error = None;
        self.probe = ProbeState::Idle;
        self.probe_slot.invalidate();
        self.device_req.invalidate();
        self.abort_polling();
        self.device = DeviceFlowState::Idle;

        let same_token_url = !self.token_url.is_empty()
            && normalize_profile_url(next_url).is_ok_and(|norm| norm == self.token_url);
        if (!self.token.is_empty() || self.login.is_some()) && !same_token_url {
            self.token.clear();
            self.token_url.clear();
            self.login = None;
            self.token_modified = true;
        }
    }

    pub fn begin_probe(&mut self, save_after: bool) -> Result<ModalProbeStart, String> {
        self.save_error = None;
        let normalized = match normalize_profile_url(&self.url) {
            Ok(u) => u,
            Err(err) => {
                let msg = err.to_string();
                self.probe = ProbeState::Error(msg.clone());
                self.probe_slot.invalidate();
                if save_after {
                    self.save_error = Some(msg.clone());
                }
                return Err(msg);
            }
        };
        self.url = normalized.clone();
        let token = self.probe_slot.begin_with(ProbeRequestMeta { save_after });
        self.probe = ProbeState::Checking;
        let existing_token =
            (!self.token.is_empty() && self.token_url == normalized).then(|| self.token.clone());
        Ok(ModalProbeStart {
            normalized_url: normalized,
            token,
            existing_token,
        })
    }

    pub fn on_name_changed(&mut self, next_name: &str) {
        self.name = next_name.to_string();
    }

    pub fn clear_token(&mut self) {
        self.token.clear();
        self.token_url.clear();
        self.login = None;
        self.token_modified = true;
        self.token_load_error = None;
    }

    pub fn capability_report(&self, app_version: &str) -> Option<CapabilityReport> {
        match &self.probe {
            ProbeState::Ok { url, meta, .. } => Some(evaluate_server_capabilities(
                Some(meta),
                &EvaluateCapabilitiesOptions {
                    is_remote: !is_loopback_url(url),
                    meta_legacy: false,
                    app_version: app_version.to_string(),
                    ..EvaluateCapabilitiesOptions::default()
                },
            )),
            ProbeState::Legacy { url, .. } => Some(evaluate_server_capabilities(
                None,
                &EvaluateCapabilitiesOptions {
                    is_remote: !is_loopback_url(url),
                    meta_legacy: true,
                    app_version: app_version.to_string(),
                    ..EvaluateCapabilitiesOptions::default()
                },
            )),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn bearer_blocked(&self, app_version: &str) -> bool {
        self.capability_report(app_version)
            .is_some_and(|report| !report.supports_bearer_auth)
    }

    pub fn has_checked_url(&self, normalized_url: &str) -> bool {
        match &self.probe {
            ProbeState::Ok { url, .. } | ProbeState::Legacy { url, .. } => url == normalized_url,
            _ => false,
        }
    }

    pub fn effective_auth_for_save(
        &self,
        normalized_url: &str,
    ) -> (Option<String>, Option<String>) {
        if !self.token.is_empty() && self.token_url == normalized_url {
            (Some(self.token.clone()), self.login.clone())
        } else {
            (None, self.login.clone())
        }
    }
}

pub fn render_profile_modal(
    state: &ProfileModalState,
    url_input: &Entity<InputState>,
    name_input: &Entity<InputState>,
    app_version: &str,
    window: &mut Window,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let is_edit = state.editing_profile().is_some();
    let cap_report = state.capability_report(app_version);
    let bearer_blocked = cap_report
        .as_ref()
        .is_some_and(|report| !report.supports_bearer_auth);

    let url_row = h_flex()
        .gap_2p5()
        .items_center()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(with_text_input_context_menu(
                    TextInputTarget::ProfileUrl,
                    Input::new(url_input),
                    cx,
                )),
        )
        .child(
            Button::new("profile-modal-probe")
                .secondary()
                .loading(matches!(state.probe, ProbeState::Checking))
                .disabled(matches!(state.probe, ProbeState::Checking))
                .label("연결 확인")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.probe_modal_server(false, window, cx);
                })),
        );

    let probe_banner: Option<AnyElement> = match &state.probe {
        ProbeState::Ok {
            meta,
            local_no_auth,
            ..
        } => {
            let mut badges = h_flex()
                .gap_2()
                .flex_wrap()
                .items_center()
                .child(IconName::CircleCheck)
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .font_semibold()
                        .text_color(palette.success.s800)
                        .child(meta.name.clone()),
                )
                .child(pill_badge(
                    meta.mode.clone(),
                    PillTone::Info,
                    &palette,
                    None,
                ));
            if meta.capabilities.iter().any(|c| c == "web_push") {
                badges = badges.child(pill_badge("Web Push", PillTone::Success, &palette, None));
            }
            if !meta.version.trim().is_empty() {
                badges = badges.child(
                    div()
                        .text_size(text_secondary_size())
                        .font_family(theme.typography.mono_family.clone())
                        .text_color(palette.success.s800)
                        .child(meta.version.clone()),
                );
            }
            Some(
                v_flex()
                    .gap_1p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.success.s200)
                    .bg(palette.success.s50)
                    .text_color(palette.success.s800)
                    .px_3p5()
                    .py_2p5()
                    .child(badges)
                    .when(*local_no_auth, |el| {
                        el.child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.success.s700)
                                .child("로컬(127.0.0.1) 호스트 모드로 바로 연결돼요."),
                        )
                    })
                    .into_any_element(),
            )
        }
        ProbeState::Error(msg) => Some(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.danger.s200)
                .bg(palette.danger.s50)
                .text_color(palette.danger.s700)
                .px_3p5()
                .py_2p5()
                .text_size(text_secondary_size())
                .child(msg.clone())
                .into_any_element(),
        ),
        _ => None,
    };

    let compat_banner = cap_report.as_ref().and_then(|report| {
        let text = report.warning_banner.as_ref()?;
        let is_frontend = report.status == CompatibilityStatus::FrontendOutdated;
        let (border_c, bg_c, fg_c) = if is_frontend {
            (palette.info.s200, palette.info.s50, palette.info.s800)
        } else {
            (
                palette.warning.s200,
                palette.warning.s50,
                palette.warning.s800,
            )
        };
        Some(
            div()
                .rounded_lg()
                .border_1()
                .border_color(border_c)
                .bg(bg_c)
                .text_color(fg_c)
                .px_3p5()
                .py_2p5()
                .text_size(text_secondary_size())
                .child(text.clone())
                .into_any_element(),
        )
    });

    let color_swatches = PROFILE_COLOR_ORDER.into_iter().fold(
        h_flex().gap_2().items_center().pt_1(),
        |row, candidate| {
            let tokens = profile_color_tokens(&palette, candidate);
            let active = state.color == candidate;
            row.child(
                div()
                    .id(("profile-color", candidate as usize))
                    .cursor_pointer()
                    .size(rems(1.85))
                    .rounded_full()
                    .bg(tokens.dot)
                    .border_2()
                    .border_color(if active {
                        palette.text_main
                    } else {
                        palette.border
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_modal_color(candidate, cx);
                    })),
            )
        },
    );

    let auth_subtitle = if let Some(err) = &state.token_load_error {
        format!("저장소에서 토큰을 읽지 못해 기존 토큰을 유지합니다 ({err}).")
    } else if !state.token.is_empty() {
        match &state.login {
            Some(login) => format!("토큰이 저장돼 있어요 ({login})."),
            None => "토큰이 저장돼 있어요.".to_string(),
        }
    } else {
        "원격 Docker/LAN 서버는 GitHub 로그인 토큰(Bearer)이 필요해요. 로컬(127.0.0.1) 호스트는 생략할 수 있어요.".to_string()
    };

    let device_box = match &state.device {
        DeviceFlowState::Waiting { device, copied, .. } => {
            let user_code = device.user_code.clone();
            let copy_code = user_code.clone();
            let verify_uri = device.verification_uri.clone();
            let mins = (device.expires_in / 60).max(1);
            Some(
                v_flex()
                    .gap_2()
                    .mt_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_3p5()
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_main)
                            .child("GitHub에 아래 코드를 입력하면 자동으로 토큰이 저장돼요."),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .items_center()
                            .child(
                                div()
                                    .font_family(theme.typography.mono_family.clone())
                                    .text_lg()
                                    .font_bold()
                                    .text_color(palette.text_main)
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(palette.grey.s100)
                                    .child(user_code),
                            )
                            .child(
                                Button::new("device-code-copy")
                                    .secondary()
                                    .icon(IconName::Copy)
                                    .label(if *copied {
                                        "복사됨"
                                    } else {
                                        "코드 복사"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_code.clone(),
                                        ));
                                        this.mark_device_code_copied(cx);
                                    })),
                            )
                            .child(
                                Button::new("device-code-open")
                                    .secondary()
                                    .icon(IconName::ExternalLink)
                                    .label("GitHub에서 입력")
                                    .on_click(move |_, _, cx| {
                                        cx.open_url(&verify_uri);
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child(format!("확인 기다리는 중… ({mins}분 유효)")),
                    )
                    .into_any_element(),
            )
        }
        DeviceFlowState::Error(msg) => Some(
            div()
                .mt_2()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(msg.clone())
                .into_any_element(),
        ),
        DeviceFlowState::Idle | DeviceFlowState::Starting => None,
    };

    let auth_panel = v_flex()
        .gap_2p5()
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .bg(palette.grey.s50)
        .p_4()
        .child(
            h_flex()
                .justify_between()
                .items_start()
                .gap_3()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child("원격 서버 인증 (GitHub Device Flow)"),
                        )
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child(auth_subtitle),
                        ),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .when(!state.token.is_empty(), |row| {
                            row.child(
                                Button::new("profile-clear-token")
                                    .secondary()
                                    .label("토큰 지우기")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_modal_token(cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new("profile-device-login")
                                .secondary()
                                .icon(IconName::Github)
                                .loading(matches!(state.device, DeviceFlowState::Starting))
                                .disabled(
                                    bearer_blocked
                                        || matches!(state.device, DeviceFlowState::Starting),
                                )
                                .label(if state.token.is_empty() {
                                    "GitHub로 로그인"
                                } else {
                                    "다시 로그인"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_modal_device_login(window, cx);
                                })),
                        ),
                ),
        )
        .when(bearer_blocked, |el| {
            el.child(
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.warning.s200)
                    .bg(palette.warning.s50)
                    .text_color(palette.warning.s800)
                    .px_3()
                    .py_2p5()
                    .text_size(text_secondary_size())
                    .child("이 서버는 원격 Bearer 인증(bearer_auth)을 지원하지 않아 원격 로그인을 사용할 수 없어요. 서버를 최신 버전으로 업데이트하세요."),
            )
        })
        .when_some(device_box, |el, box_el| el.child(box_el));

    let body = v_flex()
        .id("profile-modal-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .gap_4()
        .px_6()
        .py_5()
        .child(
            v_flex()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("서버 주소 (URL)"),
                )
                .child(url_row)
                .when_some(probe_banner, |el, banner| el.child(banner))
                .when_some(compat_banner, |el, banner| el.child(banner)),
        )
        .child(
            h_flex()
                .gap_4()
                .items_start()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child("표시 이름"),
                        )
                        .child(with_text_input_context_menu(
                            TextInputTarget::ProfileName,
                            Input::new(name_input),
                            cx,
                        )),
                )
                .child(
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child("식별 색상"),
                        )
                        .child(color_swatches),
                ),
        )
        .child(auth_panel)
        .when_some(state.save_error.clone(), |el, err| {
            el.child(
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.danger.s200)
                    .bg(palette.danger.s50)
                    .text_color(palette.danger.s700)
                    .px_3p5()
                    .py_2p5()
                    .text_size(text_secondary_size())
                    .child(err),
            )
        });

    let footer = h_flex()
        .flex_shrink_0()
        .justify_between()
        .items_center()
        .border_t_1()
        .border_color(palette.border)
        .bg(palette.grey.s50)
        .px_6()
        .py_3p5()
        .child(div().when(is_edit, |slot| {
            slot.child(
                Button::new("profile-modal-delete")
                    .danger()
                    .outline()
                    .icon(IconName::Delete)
                    .label(if state.confirm_delete {
                        "정말 삭제할까요?"
                    } else {
                        "프로필 삭제"
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.delete_modal_profile(window, cx);
                    })),
            )
        }))
        .child(
            h_flex()
                .gap_2p5()
                .items_center()
                .child(
                    Button::new("profile-modal-cancel")
                        .secondary()
                        .label("취소")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_profile_modal(window, cx);
                        })),
                )
                .child(
                    Button::new("profile-modal-save")
                        .primary()
                        .loading(state.is_saving())
                        .disabled(state.is_saving())
                        .label("저장 후 전환")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_modal_profile(window, cx);
                        })),
                ),
        );

    let viewport_h = window.viewport_size().height;
    let rem_size = window.rem_size();
    let has_expanded_content = !matches!(state.probe, ProbeState::Idle | ProbeState::Checking)
        || !matches!(
            state.device,
            DeviceFlowState::Idle | DeviceFlowState::Starting
        )
        || cap_report
            .as_ref()
            .is_some_and(|r| r.warning_banner.is_some())
        || state.save_error.is_some();
    let preferred_h = if has_expanded_content {
        rems(44.)
    } else {
        rems(35.)
    }
    .to_pixels(rem_size);
    let max_h = (viewport_h - rems(3.).to_pixels(rem_size)).max(px(360.));
    let card_h = preferred_h.min(max_h);

    div()
        .id("profile-modal-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0., 0., 0., 0.55))
        .p_6()
        .on_click(cx.listener(|this, _, window, cx| {
            this.close_profile_modal(window, cx);
        }))
        .child(
            v_flex()
                .id("profile-modal-card")
                .w(rems(38.))
                .max_w_full()
                .h(card_h)
                .max_h(max_h)
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .text_color(palette.text_main)
                .shadow_lg()
                .overflow_hidden()
                .on_click(|_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .justify_between()
                        .items_center()
                        .border_b_1()
                        .border_color(palette.border)
                        .px_6()
                        .py_4()
                        .child(
                            div()
                                .text_lg()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child(if is_edit {
                                    "서버 프로필 편집"
                                } else {
                                    "새 서버 프로필 추가"
                                }),
                        )
                        .child(
                            Button::new("profile-modal-close")
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_profile_modal(window, cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .child(body),
                )
                .child(footer),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_meta(caps: &[&str], version: &str) -> ServerMeta {
        ServerMeta {
            name: "회사 서버".to_string(),
            version: version.to_string(),
            api_version: 1,
            mode: "docker".to_string(),
            capabilities: caps.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    #[test]
    fn url_change_clears_stale_probe_device_and_mismatched_token() {
        let profile = ServerProfile {
            id: "srv-1".to_string(),
            name: "오피스".to_string(),
            url: "https://office.example.com".to_string(),
            color: ProfileColor::Primary,
            login: Some("alice".to_string()),
            meta: Some(sample_meta(
                &["bearer_auth", "fetch_sse", "file_token"],
                "v0.5.50",
            )),
            meta_legacy: false,
        };
        let mut state = ProfileModalState::new_edit(1, profile, Ok(Some("tok-123".to_string())));
        assert!(state.has_checked_url("https://office.example.com"));
        assert!(!state.token_modified);
        assert_eq!(
            state.effective_auth_for_save("https://office.example.com"),
            (Some("tok-123".to_string()), Some("alice".to_string()))
        );

        // Trailing slash normalizes to the same token URL -> token preserved.
        state.on_url_changed("https://office.example.com/");
        assert_eq!(state.token, "tok-123");
        assert_eq!(state.login.as_deref(), Some("alice"));
        assert!(!state.token_modified);
        assert_eq!(state.probe, ProbeState::Idle);

        // Different URL clears stale token & login.
        state.on_url_changed("https://other.example.com");
        assert!(state.token.is_empty());
        assert!(state.token_url.is_empty());
        assert!(state.token_modified);
        assert_eq!(state.login, None);
    }

    #[test]
    fn capability_report_flags_bearer_blocked_on_legacy_or_missing_cap() {
        let mut state = ProfileModalState::new_add(1);
        state.probe = ProbeState::Legacy {
            url: "https://old.example.com".to_string(),
            local_no_auth: false,
        };
        assert!(state.bearer_blocked(""));

        state.probe = ProbeState::Ok {
            url: "https://partial.example.com".to_string(),
            meta: sample_meta(&["fetch_sse", "file_token"], "v0.5.50"),
            local_no_auth: false,
        };
        assert!(state.bearer_blocked(""));

        state.probe = ProbeState::Ok {
            url: "http://127.0.0.1:43032".to_string(),
            meta: sample_meta(&[], "v0.5.50"),
            local_no_auth: true,
        };
        assert!(!state.bearer_blocked(""));
    }

    #[test]
    fn keyring_read_error_preserves_existing_token_until_modified() {
        let profile = ServerProfile {
            id: "srv-err".to_string(),
            name: "오피스".to_string(),
            url: "https://office.example.com".to_string(),
            color: ProfileColor::Primary,
            login: Some("alice".to_string()),
            meta: None,
            meta_legacy: false,
        };
        let mut state = ProfileModalState::new_edit(2, profile, Err("keyring locked".to_string()));
        assert!(!state.token_modified);
        assert_eq!(state.token_load_error.as_deref(), Some("keyring locked"));
        assert_eq!(
            state.effective_auth_for_save("https://office.example.com"),
            (None, Some("alice".to_string()))
        );

        state.clear_token();
        assert!(state.token_modified);
        assert!(state.token_load_error.is_none());
    }

    #[test]
    fn url_change_and_manual_reprobe_reset_in_flight_saving_state() {
        let mut state = ProfileModalState::new_add(1);
        state.url = "https://typo.example.com".to_string();

        // Save-triggered probe enters checking + saving state.
        let save_probe = state.begin_probe(true).expect("valid url");
        assert!(state.is_saving());
        assert_eq!(state.probe, ProbeState::Checking);
        assert!(state.probe_slot.is_current(save_probe.token));

        // Editing URL while save probe is in flight cancels saving and invalidates token.
        state.on_url_changed("https://fixed.example.com");
        assert!(!state.is_saving());
        assert_eq!(state.probe, ProbeState::Idle);
        assert!(!state.probe_slot.is_current(save_probe.token));

        // Starting a manual probe (save_after = false) while saving is true also clears saving.
        let save_probe2 = state.begin_probe(true).expect("valid url");
        assert!(state.is_saving());
        let manual_probe = state.begin_probe(false).expect("valid url");
        assert!(!state.is_saving());
        assert_eq!(state.probe, ProbeState::Checking);
        assert!(!state.probe_slot.is_current(save_probe2.token));
        assert!(state.probe_slot.is_current(manual_probe.token));
        assert_ne!(manual_probe.token, save_probe2.token);

        // Manual probe on an invalid URL while saving is true also clears saving.
        let save_probe3 = state.begin_probe(true).expect("valid url");
        assert!(state.is_saving());
        state.url = "not a url".to_string();
        assert!(state.begin_probe(false).is_err());
        assert!(!state.is_saving());
        assert!(!state.probe_slot.is_current(save_probe3.token));
        assert!(matches!(state.probe, ProbeState::Error(_)));
        assert!(state.save_error.is_none());
    }
}
