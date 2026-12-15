use crate::shell::DesktopShell;
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{PillTone, format_relative_time, pill_badge, text_secondary_size};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, rems,
};
use tokio::task::AbortHandle;
use tp_core::{
    ChatLiveTurn, ChatMessage, ChatMessagesResponse, ChatStreamConnection, ChatToolStatus,
    Conversation, MarkdownSegment, Project, ServerProfile, encode_hash_segment,
    has_web_only_features, parse_markdown_segments, profile_web_url,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingProjectsTarget {
    pub project_id: Option<String>,
    pub conversation_id: Option<String>,
    pub select_for_chat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectsLoadedAction {
    Ignore,
    None,
    SelectProject {
        project_id: String,
        target_conversation_id: Option<String>,
    },
    ClearSelection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConversationsLoadedAction {
    Ignore,
    None,
    SelectConversation(String),
    ClearConversation,
}

#[derive(Debug, Default)]
pub struct ChatViewState {
    pub loaded_profile_id: Option<String>,
    pub projects_req_seq: u64,
    pub pending_projects_target: Option<PendingProjectsTarget>,
    pub projects: Vec<Project>,
    pub projects_loading: bool,
    pub projects_error: Option<String>,
    pub selected_project_id: Option<String>,

    pub conversations_req_seq: u64,
    pub pending_conversation_target: Option<String>,
    pub conversations: Vec<Conversation>,
    pub conversations_loading: bool,
    pub conversations_error: Option<String>,
    pub selected_conversation_id: Option<String>,

    pub thread: Option<ChatMessagesResponse>,
    pub thread_loading: bool,
    pub thread_error: Option<String>,

    pub live_turn: Option<ChatLiveTurn>,
    pub stream_abort: Option<AbortHandle>,
    pub fallback_poll_abort: Option<AbortHandle>,
    pub stream_seq: u64,

    pub sending: bool,
    pub send_error: Option<String>,
    pub creating_conversation: bool,
    pub stopping: bool,
}

impl Drop for ChatViewState {
    fn drop(&mut self) {
        self.abort_stream();
    }
}

impl ChatViewState {
    pub fn abort_fallback_poll(&mut self) {
        if let Some(handle) = self.fallback_poll_abort.take() {
            handle.abort();
        }
    }

    pub fn abort_stream(&mut self) {
        self.stream_seq = self.stream_seq.wrapping_add(1);
        if let Some(handle) = self.stream_abort.take() {
            handle.abort();
        }
        self.abort_fallback_poll();
    }

    pub fn can_send(&self) -> bool {
        self.selected_project_id.is_some()
            && !self.sending
            && !self.creating_conversation
            && self.live_turn.is_none()
    }

    pub fn clear_pending_navigation(&mut self) {
        self.pending_projects_target = None;
        self.pending_conversation_target = None;
    }

    pub fn begin_projects_load(
        &mut self,
        target_project_id: Option<String>,
        target_conversation_id: Option<String>,
        select_for_chat: bool,
    ) -> u64 {
        if select_for_chat || target_project_id.is_some() || target_conversation_id.is_some() {
            self.pending_projects_target = Some(PendingProjectsTarget {
                project_id: target_project_id,
                conversation_id: target_conversation_id,
                select_for_chat,
            });
        }
        self.projects_req_seq = self.projects_req_seq.wrapping_add(1);
        self.projects_loading = true;
        self.projects_error = None;
        self.projects_req_seq
    }

    pub fn resolve_projects_loaded(
        &mut self,
        active_profile_id: Option<&str>,
        event_profile_id: &str,
        req_seq: u64,
        route_chat_target: Option<(&str, Option<&str>)>,
        result: Result<Vec<Project>, String>,
    ) -> ProjectsLoadedAction {
        if active_profile_id != Some(event_profile_id) || self.projects_req_seq != req_seq {
            return ProjectsLoadedAction::Ignore;
        }
        self.projects_loading = false;
        match result {
            Ok(projects) => {
                self.loaded_profile_id = Some(event_profile_id.to_string());
                self.projects_error = None;
                let pending = self.pending_projects_target.take();
                let select_for_chat = pending.as_ref().is_some_and(|p| p.select_for_chat);
                let pending_pid = pending.as_ref().and_then(|p| p.project_id.clone());
                let pending_cid = pending.and_then(|p| p.conversation_id);
                let active_chat_route_pid = route_chat_target.map(|(pid, _)| pid.to_string());
                let active_chat_route_cid =
                    route_chat_target.and_then(|(_, cid)| cid.map(str::to_string));
                let should_select = select_for_chat || active_chat_route_pid.is_some();
                let chosen = pending_pid
                    .clone()
                    .filter(|pid| projects.iter().any(|p| p.id == *pid))
                    .or_else(|| {
                        active_chat_route_pid
                            .clone()
                            .filter(|pid| projects.iter().any(|p| p.id == *pid))
                    })
                    .or_else(|| {
                        self.selected_project_id
                            .clone()
                            .filter(|pid| projects.iter().any(|p| p.id == *pid))
                    });
                self.projects = projects;
                if !should_select {
                    return ProjectsLoadedAction::None;
                }
                if let Some(pid) = chosen {
                    let pending_cid_for_chosen =
                        if pending_pid.is_none() || pending_pid.as_deref() == Some(pid.as_str()) {
                            pending_cid
                        } else {
                            None
                        };
                    let target_conversation_id = pending_cid_for_chosen.or_else(|| {
                        if active_chat_route_pid.as_deref() == Some(pid.as_str()) {
                            active_chat_route_cid
                        } else {
                            None
                        }
                    });
                    let target_already_active_or_loading = match target_conversation_id.as_deref() {
                        None => true,
                        Some(cid) => {
                            self.selected_conversation_id.as_deref() == Some(cid)
                                || self.pending_conversation_target.as_deref() == Some(cid)
                        }
                    };
                    let already_loaded_same = self.selected_project_id.as_deref()
                        == Some(pid.as_str())
                        && target_already_active_or_loading
                        && !select_for_chat;
                    if already_loaded_same {
                        ProjectsLoadedAction::None
                    } else {
                        ProjectsLoadedAction::SelectProject {
                            project_id: pid,
                            target_conversation_id,
                        }
                    }
                } else {
                    self.selected_project_id = None;
                    self.conversations.clear();
                    self.selected_conversation_id = None;
                    self.pending_conversation_target = None;
                    self.thread = None;
                    ProjectsLoadedAction::ClearSelection
                }
            }
            Err(err) => {
                self.projects_error = Some(err);
                ProjectsLoadedAction::None
            }
        }
    }

    pub fn begin_conversations_load(&mut self, target_conversation_id: Option<String>) -> u64 {
        if target_conversation_id.is_some() {
            self.pending_conversation_target = target_conversation_id;
        }
        self.conversations_req_seq = self.conversations_req_seq.wrapping_add(1);
        self.conversations_loading = true;
        self.conversations_error = None;
        self.conversations_req_seq
    }

    pub fn resolve_conversations_loaded(
        &mut self,
        active_profile_id: Option<&str>,
        event_profile_id: &str,
        project_id: &str,
        req_seq: u64,
        on_project_chat: bool,
        result: Result<Vec<Conversation>, String>,
    ) -> ConversationsLoadedAction {
        if active_profile_id != Some(event_profile_id)
            || self.selected_project_id.as_deref() != Some(project_id)
            || self.conversations_req_seq != req_seq
        {
            return ConversationsLoadedAction::Ignore;
        }
        self.conversations_loading = false;
        match result {
            Ok(convs) => {
                self.conversations_error = None;
                let target_conversation_id = self.pending_conversation_target.take();
                let chosen = target_conversation_id
                    .filter(|cid| convs.iter().any(|c| c.id == *cid))
                    .or_else(|| {
                        self.selected_conversation_id
                            .clone()
                            .filter(|cid| convs.iter().any(|c| c.id == *cid))
                    })
                    .or_else(|| convs.first().map(|c| c.id.clone()));
                self.conversations = convs;
                if let Some(cid) = chosen {
                    let needs_load = self.selected_conversation_id.as_deref()
                        != Some(cid.as_str())
                        || self.thread.is_none();
                    if needs_load && on_project_chat {
                        ConversationsLoadedAction::SelectConversation(cid)
                    } else {
                        ConversationsLoadedAction::None
                    }
                } else {
                    self.abort_stream();
                    self.selected_conversation_id = None;
                    self.thread = None;
                    self.live_turn = None;
                    ConversationsLoadedAction::ClearConversation
                }
            }
            Err(err) => {
                self.conversations_error = Some(err);
                ConversationsLoadedAction::None
            }
        }
    }

    pub fn reset_for_profile_switch(&mut self) {
        self.abort_stream();
        self.loaded_profile_id = None;
        self.projects_req_seq = self.projects_req_seq.wrapping_add(1);
        self.pending_projects_target = None;
        self.projects.clear();
        self.projects_loading = false;
        self.projects_error = None;
        self.selected_project_id = None;
        self.conversations_req_seq = self.conversations_req_seq.wrapping_add(1);
        self.pending_conversation_target = None;
        self.conversations.clear();
        self.conversations_loading = false;
        self.conversations_error = None;
        self.selected_conversation_id = None;
        self.thread = None;
        self.thread_loading = false;
        self.thread_error = None;
        self.live_turn = None;
        self.sending = false;
        self.send_error = None;
        self.creating_conversation = false;
        self.stopping = false;
    }

    pub fn current_web_hash(&self) -> String {
        match (
            self.selected_project_id.as_deref(),
            self.selected_conversation_id.as_deref(),
        ) {
            (Some(p), Some(c)) if !p.is_empty() && !c.is_empty() => {
                format!(
                    "#projects/{}/chat/{}",
                    encode_hash_segment(p),
                    encode_hash_segment(c)
                )
            }
            (Some(p), _) if !p.is_empty() => format!("#projects/{}/chat", encode_hash_segment(p)),
            _ => "#projects".to_string(),
        }
    }
}

pub fn render_chat_view(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    composer_input: &Entity<TextareaState>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let state = &shell.chat_state;

    let web_hash = state.current_web_hash();
    let web_url = profile.map(|p| profile_web_url(p, Some(&web_hash)));

    // Left pane: conversation list for the active project
    let left_pane = render_left_pane(state, &palette, cx);

    // Right pane: message timeline + streaming bubble + composer
    let right_pane = render_thread_pane(state, web_url, composer_input, &theme, cx);

    h_flex()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(left_pane)
        .child(right_pane)
        .into_any_element()
}

fn render_left_pane(
    state: &ChatViewState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mut conv_list = v_flex()
        .id("chat-conv-list-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .p_2p5()
        .gap_1p5();

    if state.projects_loading && state.projects.is_empty() {
        conv_list = conv_list.child(
            div()
                .p_3()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("프로젝트를 불러오는 중…"),
        );
    } else if let Some(err) = state
        .projects_error
        .as_ref()
        .filter(|_| state.projects.is_empty())
    {
        conv_list = conv_list.child(
            div()
                .p_3()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(err.clone()),
        );
    } else if state.projects.is_empty() {
        conv_list = conv_list.child(
            div()
                .p_3()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("등록된 프로젝트가 없어요."),
        );
    } else if state.conversations_loading && state.conversations.is_empty() {
        conv_list = conv_list.child(
            div()
                .p_3()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("대화 목록을 불러오는 중…"),
        );
    } else if let Some(err) = &state.conversations_error {
        conv_list = conv_list.child(
            div()
                .p_3()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(err.clone()),
        );
    } else if state.conversations.is_empty() {
        conv_list = conv_list.child(
            div()
                .p_3()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("아직 대화가 없어요. 아래 입력창에서 새 대화를 시작하거나 '새 대화'를 누르세요."),
        );
    } else {
        for (idx, conv) in state.conversations.iter().enumerate() {
            let cid = conv.id.clone();
            let active = state.selected_conversation_id.as_deref() == Some(conv.id.as_str());
            let title = if conv.title.trim().is_empty() {
                "제목 없는 대화".to_string()
            } else {
                conv.title.clone()
            };
            let unread = conv.unread.unwrap_or(0);
            let running = conv.running.unwrap_or(0) > 0;
            let time_label = format_relative_time(&conv.updated_at);

            conv_list = conv_list.child(
                v_flex()
                    .id(("chat-conv-item", idx))
                    .cursor_pointer()
                    .gap_1p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(if active {
                        palette.primary_scale.s300
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .bg(if active {
                        palette.primary_scale.s50
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| if active { s } else { s.bg(palette.grey.s50) })
                    .px_3()
                    .py_2p5()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_chat_conversation(cid.clone(), cx);
                    }))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(if active {
                                        palette.primary
                                    } else {
                                        palette.text_main
                                    })
                                    .child(title),
                            )
                            .when(running, |row| {
                                row.child(pill_badge("실행 중", PillTone::Info, palette, None))
                            })
                            .when(unread > 0, |row| {
                                row.child(pill_badge(
                                    unread.to_string(),
                                    PillTone::Primary,
                                    palette,
                                    None,
                                ))
                            }),
                    )
                    .when_some(
                        conv.preview
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty()),
                        |col, prev| {
                            col.child(
                                div()
                                    .truncate()
                                    .text_size(text_secondary_size())
                                    .text_color(palette.text_muted)
                                    .child(prev.to_string()),
                            )
                        },
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child(conv.repo.clone())
                            .child(time_label),
                    ),
            );
        }
    }

    v_flex()
        .w(rems(19.5))
        .flex_shrink_0()
        .h_full()
        .border_r_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .p_3p5()
                .border_b_1()
                .border_color(palette.border)
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .font_semibold()
                        .text_color(palette.text_muted)
                        .child("대화 목록"),
                )
                .child(
                    Button::new("chat-new-conv")
                        .secondary()
                        .small()
                        .icon(IconName::Plus)
                        .loading(state.creating_conversation)
                        .disabled(
                            state.creating_conversation
                                || state.selected_project_id.is_none(),
                        )
                        .label("새 대화")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.create_new_chat_conversation(cx);
                        })),
                ),
        )
        .child(conv_list)
        .into_any_element()
}

fn render_thread_pane(
    state: &ChatViewState,
    web_url: Option<String>,
    composer_input: &Entity<TextareaState>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let selected_project = state
        .selected_project_id
        .as_deref()
        .and_then(|pid| state.projects.iter().find(|p| p.id == pid));

    let thread_title = state
        .thread
        .as_ref()
        .map(|t| {
            if t.conversation.title.trim().is_empty() {
                "제목 없는 대화".to_string()
            } else {
                t.conversation.title.clone()
            }
        })
        .or_else(|| selected_project.map(|p| format!("{} · 새 대화", p.name)))
        .unwrap_or_else(|| "대화를 선택하세요".to_string());

    let mut timeline = v_flex()
        .id("chat-timeline-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .p_6()
        .gap_4();

    if let Some(err) = &state.thread_error {
        timeline = timeline.child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.danger.s200)
                .bg(palette.danger.s50)
                .p_3p5()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s800)
                .child(err.clone()),
        );
    }

    if state.thread_loading && state.thread.is_none() {
        timeline = timeline.child(
            div()
                .text_sm()
                .text_color(palette.text_muted)
                .child("메시지를 불러오는 중…"),
        );
    } else if let Some(thread) = &state.thread {
        let has_live_turn = state.live_turn.is_some();
        let visible_messages: Vec<&ChatMessage> = thread
            .messages
            .iter()
            .filter(|msg| should_render_thread_message(msg, has_live_turn))
            .collect();
        if visible_messages.is_empty() && !has_live_turn {
            timeline = timeline.child(
                div()
                    .rounded_xl()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_5()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("아직 메시지가 없어요. 아래에서 첫 메시지를 보내 보세요."),
            );
        } else {
            for (msg_idx, msg) in visible_messages.into_iter().enumerate() {
                timeline =
                    timeline.child(render_chat_message(msg_idx, msg, web_url.as_deref(), theme));
            }
        }
    } else if state.thread_error.is_none() {
        timeline = timeline.child(
            div()
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .p_5()
                .text_sm()
                .text_color(palette.text_muted)
                .child("왼쪽에서 대화를 선택하거나, 아래 입력창에 메시지를 입력해 새 대화를 시작하세요."),
        );
    }

    if let Some(live) = &state.live_turn {
        timeline = timeline.child(render_live_turn_bubble(
            live,
            state.stopping,
            web_url.as_deref(),
            theme,
            cx,
        ));
    }

    let is_streaming = state.live_turn.is_some();
    let can_send = state.can_send();

    let composer = v_flex()
        .gap_2p5()
        .border_t_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .px_5()
        .py_4()
        .when_some(state.send_error.clone(), |col, err| {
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
                    .child(err),
            )
        })
        .child(Textarea::new(composer_input).h(rems(5.5)))
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child(format!(
                            "Enter 또는 {}로 전송 · Shift+Enter 줄바꿈 · 이미지 주석·HTML 아티팩트는 웹에서 열기",
                            crate::ui::send_shortcut_label()
                        )),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .when(is_streaming, |row| {
                            row.child(
                                Button::new("chat-stop-btn")
                                    .danger()
                                    .outline()
                                    .loading(state.stopping)
                                    .disabled(state.stopping)
                                    .label("중지")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.stop_active_chat_turn(cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new("chat-send-btn")
                                .primary()
                                .loading(state.sending)
                                .disabled(!can_send)
                                .label("전송")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_chat_composer(window, cx);
                                })),
                        ),
                ),
        );

    v_flex()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .bg(palette.background)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .px_6()
                .py_3()
                .border_b_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_base()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(thread_title),
                        )
                        .when_some(selected_project, |row, p| {
                            row.child(pill_badge(p.name.clone(), PillTone::Info, &palette, None))
                        }),
                )
                .when_some(web_url, |row, url| {
                    row.child(
                        Button::new("chat-thread-web-link")
                            .ghost()
                            .small()
                            .icon(IconName::ExternalLink)
                            .label("웹에서 고급 기능 열기")
                            .on_click(move |_, _, cx| {
                                cx.open_url(&url);
                            }),
                    )
                }),
        )
        .child(timeline)
        .child(composer)
        .into_any_element()
}

pub(crate) fn should_render_thread_message(msg: &ChatMessage, has_live_turn: bool) -> bool {
    if msg.role == "user" || msg.text.is_some() {
        return true;
    }
    if has_live_turn {
        return false;
    }
    msg.failed || !msg.attachments.is_empty()
}

fn render_chat_message(
    msg_idx: usize,
    msg: &ChatMessage,
    web_url: Option<&str>,
    theme: &TpTheme,
) -> AnyElement {
    let palette = theme.palette;
    let is_user = msg.role == "user";
    let role_label = if is_user {
        "나".to_string()
    } else if msg.role == "compaction" {
        "대화 요약".to_string()
    } else {
        msg.agent
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|a| format!("에이전트 ({a})"))
            .unwrap_or_else(|| "에이전트".to_string())
    };
    let time_label = format_relative_time(&msg.ts);
    let body_text = msg.text.as_deref().unwrap_or("");
    let web_only = has_web_only_features(msg.text.as_deref(), &msg.attachments);

    let mut card = v_flex()
        .w_full()
        .max_w(rems(58.))
        .gap_2p5()
        .rounded_xl()
        .border_1()
        .border_color(if msg.failed {
            palette.danger.s300
        } else if is_user {
            palette.primary_scale.s200
        } else {
            palette.border
        })
        .bg(if is_user {
            palette.primary_scale.s50
        } else {
            palette.surface
        })
        .p_4()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .child(pill_badge(
                            role_label,
                            if is_user {
                                PillTone::Primary
                            } else {
                                PillTone::Neutral
                            },
                            &palette,
                            None,
                        ))
                        .when(msg.failed, |row| {
                            row.child(pill_badge("실패", PillTone::Danger, &palette, None))
                        }),
                )
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child(time_label),
                ),
        );

    card = render_markdown_body(card, "chat-msg", msg_idx * 1000, body_text, web_url, theme);

    if !msg.attachments.is_empty() {
        let mut att_row = h_flex().flex_wrap().gap_1p5().pt_1();
        for att in &msg.attachments {
            att_row = att_row.child(pill_badge(
                format!("{} ({}B)", att.name, att.size),
                if att.image {
                    PillTone::Info
                } else {
                    PillTone::Neutral
                },
                &palette,
                None,
            ));
        }
        card = card.child(att_row);
    }

    if web_only && let Some(url) = web_url.map(str::to_string) {
        card = card.child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.info.s200)
                .bg(palette.info.s50)
                .px_3()
                .py_2()
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.info.s800)
                        .child(
                            "HTML 아티팩트 미리보기 및 이미지 주석 편집은 웹에서 사용할 수 있어요.",
                        ),
                )
                .child(
                    Button::new(("msg-open-web", msg_idx))
                        .secondary()
                        .small()
                        .icon(IconName::ExternalLink)
                        .label("웹에서 열기")
                        .on_click(move |_, _, cx| {
                            cx.open_url(&url);
                        }),
                ),
        );
    }

    card.into_any_element()
}

fn render_live_turn_bubble(
    live: &ChatLiveTurn,
    stopping: bool,
    web_url: Option<&str>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let conn_tone = match live.connection {
        ChatStreamConnection::Live => PillTone::Success,
        ChatStreamConnection::Connecting | ChatStreamConnection::Reconnecting => PillTone::Info,
        ChatStreamConnection::Fallback => PillTone::Warning,
    };

    let mut card = v_flex()
        .w_full()
        .max_w(rems(58.))
        .gap_2p5()
        .rounded_xl()
        .border_1()
        .border_color(palette.primary_scale.s300)
        .bg(palette.surface)
        .p_4()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_1p5()
                        .items_center()
                        .child(pill_badge(
                            live.agent
                                .as_deref()
                                .map(|a| format!("에이전트 ({a})"))
                                .unwrap_or_else(|| "에이전트".to_string()),
                            PillTone::Primary,
                            &palette,
                            None,
                        ))
                        .child(pill_badge(
                            live.connection.label(),
                            conn_tone,
                            &palette,
                            None,
                        ))
                        .when_some(live.status.as_ref(), |row, st| {
                            let label = if st.detail.trim().is_empty() {
                                st.phase.label().to_string()
                            } else {
                                format!("{} · {}", st.phase.label(), st.detail)
                            };
                            row.child(pill_badge(label, PillTone::Info, &palette, None))
                        }),
                )
                .child(
                    Button::new("live-turn-stop")
                        .danger()
                        .outline()
                        .small()
                        .loading(stopping)
                        .disabled(stopping)
                        .label("중지")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.stop_active_chat_turn(cx);
                        })),
                ),
        );

    if !live.tools.is_empty() {
        let mut tools_col = v_flex().gap_1p5();
        for tool in live.tools.iter().rev().take(6).rev() {
            let tone = match tool.status {
                ChatToolStatus::Running => PillTone::Info,
                ChatToolStatus::Completed => PillTone::Success,
                ChatToolStatus::Failed => PillTone::Danger,
            };
            tools_col = tools_col.child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .text_size(text_secondary_size())
                    .child(pill_badge(tool.status.label(), tone, &palette, None))
                    .child(
                        div()
                            .font_family(theme.typography.mono_family.clone())
                            .font_semibold()
                            .text_color(palette.text_main)
                            .child(tool.name.clone()),
                    )
                    .when(!tool.summary.trim().is_empty(), |row| {
                        row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(palette.text_muted)
                                .child(tool.summary.clone()),
                        )
                    }),
            );
        }
        card = card.child(tools_col);
    }

    if live.text.trim().is_empty() {
        card = card.child(
            div()
                .text_sm()
                .text_color(palette.text_muted)
                .child("응답을 생성하고 있어요…"),
        );
    } else {
        card = render_markdown_body(card, "chat-live", 0, &live.text, web_url, theme);
    }

    card.into_any_element()
}

fn render_markdown_body(
    mut container: gpui_kit::Div,
    id_prefix: &'static str,
    base_id: usize,
    source: &str,
    web_url: Option<&str>,
    theme: &TpTheme,
) -> gpui_kit::Div {
    let palette = theme.palette;
    let segments = parse_markdown_segments(source);
    if segments.is_empty() {
        return container;
    }
    for (seg_idx, seg) in segments.into_iter().enumerate() {
        let elem_idx = base_id + seg_idx;
        match seg {
            MarkdownSegment::Text(prose) => {
                container = container.child(
                    div()
                        .text_sm()
                        .text_color(palette.text_main)
                        .child(TextView::markdown((id_prefix, elem_idx), prose).selectable(true)),
                );
            }
            MarkdownSegment::CodeBlock {
                language,
                code,
                is_html_artifact,
            } => {
                let lang_label = language.unwrap_or_else(|| "code".to_string());
                let open_url = if is_html_artifact {
                    web_url.map(str::to_string)
                } else {
                    None
                };
                let html_id: gpui_kit::SharedString = format!("{id_prefix}-html").into();
                let scroll_id: gpui_kit::SharedString = format!("{id_prefix}-code").into();
                container = container.child(
                    v_flex()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.grey.s100)
                        .overflow_hidden()
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .px_3p5()
                                .py_1p5()
                                .border_b_1()
                                .border_color(palette.border)
                                .bg(palette.grey.s50)
                                .child(
                                    div()
                                        .font_family(theme.typography.mono_family.clone())
                                        .text_size(text_secondary_size())
                                        .font_semibold()
                                        .text_color(palette.text_muted)
                                        .child(lang_label),
                                )
                                .when_some(open_url, |row, url| {
                                    row.child(
                                        Button::new((html_id.clone(), elem_idx))
                                            .link()
                                            .small()
                                            .icon(IconName::ExternalLink)
                                            .label("HTML 아티팩트 · 웹에서 열기")
                                            .on_click(move |_, _, cx| {
                                                cx.open_url(&url);
                                            }),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id((scroll_id, elem_idx))
                                .p_3p5()
                                .overflow_x_scrollbar()
                                .font_family(theme.typography.mono_family.clone())
                                .text_size(text_secondary_size())
                                .text_color(palette.text_main)
                                .child(code),
                        ),
                );
            }
        }
    }
    container
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_view_state_formats_web_hash_and_resets_on_profile_switch() {
        let mut state = ChatViewState::default();
        state.loaded_profile_id = Some("prof-1".to_string());
        state.selected_project_id = Some("proj-a".to_string());
        state.selected_conversation_id = Some("conv-42".to_string());
        state.sending = true;
        assert_eq!(state.current_web_hash(), "#projects/proj-a/chat/conv-42");

        state.selected_conversation_id = None;
        assert_eq!(state.current_web_hash(), "#projects/proj-a/chat");

        state.reset_for_profile_switch();
        assert_eq!(state.current_web_hash(), "#projects");
        assert!(state.loaded_profile_id.is_none());
        assert!(!state.sending);
    }

    #[test]
    fn should_render_thread_message_skips_in_progress_placeholder_while_streaming() {
        let user_msg = ChatMessage {
            id: 1,
            role: "user".to_string(),
            text: Some("hello".to_string()),
            ..ChatMessage::default()
        };
        let pending_assistant = ChatMessage {
            id: 2,
            role: "assistant".to_string(),
            text: None,
            ..ChatMessage::default()
        };
        let pending_compaction = ChatMessage {
            id: 3,
            role: "compaction".to_string(),
            text: None,
            ..ChatMessage::default()
        };
        let failed_empty = ChatMessage {
            id: 4,
            role: "assistant".to_string(),
            text: None,
            failed: true,
            ..ChatMessage::default()
        };
        let finished_assistant = ChatMessage {
            id: 5,
            role: "assistant".to_string(),
            text: Some("reply".to_string()),
            ..ChatMessage::default()
        };

        assert!(should_render_thread_message(&user_msg, true));
        assert!(!should_render_thread_message(&pending_assistant, true));
        assert!(!should_render_thread_message(&pending_compaction, true));
        assert!(!should_render_thread_message(&failed_empty, true));
        assert!(should_render_thread_message(&finished_assistant, true));

        assert!(!should_render_thread_message(&pending_assistant, false));
        assert!(should_render_thread_message(&failed_empty, false));
        assert!(should_render_thread_message(&finished_assistant, false));
    }

    #[test]
    fn can_send_blocks_during_streaming_sending_and_creating() {
        let mut state = ChatViewState::default();
        assert!(!state.can_send());

        state.selected_project_id = Some("proj-a".to_string());
        assert!(state.can_send());

        state.live_turn = Some(ChatLiveTurn::default());
        assert!(!state.can_send());

        state.live_turn = None;
        state.sending = true;
        assert!(!state.can_send());

        state.sending = false;
        state.creating_conversation = true;
        assert!(!state.can_send());
    }

    fn make_project(id: &str) -> Project {
        Project {
            id: id.to_string(),
            name: id.to_string(),
            ..Project::default()
        }
    }

    fn make_conversation(id: &str, project_id: &str) -> Conversation {
        Conversation {
            id: id.to_string(),
            project_id: Some(project_id.to_string()),
            ..Conversation::default()
        }
    }

    #[test]
    fn background_projects_refresh_preserves_pending_target_conversation() {
        let mut state = ChatViewState::default();
        // 1. User opens inbox chat item (proj-a, conv-2) while projects list is empty.
        let req1 = state.begin_projects_load(
            Some("proj-a".to_string()),
            Some("conv-2".to_string()),
            true,
        );
        // 2. TargetReadDone / TopicsUpdated / InboxBatchReadDone triggers background refresh.
        let req2 = state.begin_projects_load(None, None, false);

        // 3. Stale first response is ignored without losing pending target.
        let stale = state.resolve_projects_loaded(
            Some("prof-1"),
            "prof-1",
            req1,
            Some(("proj-a", Some("conv-2"))),
            Ok(vec![make_project("proj-a")]),
        );
        assert_eq!(stale, ProjectsLoadedAction::Ignore);
        assert!(state.pending_projects_target.is_some());

        // 4. Background response arrives and still selects the pending target conversation.
        let action = state.resolve_projects_loaded(
            Some("prof-1"),
            "prof-1",
            req2,
            Some(("proj-a", Some("conv-2"))),
            Ok(vec![make_project("proj-a"), make_project("proj-b")]),
        );
        assert_eq!(
            action,
            ProjectsLoadedAction::SelectProject {
                project_id: "proj-a".to_string(),
                target_conversation_id: Some("conv-2".to_string()),
            }
        );
        assert!(state.pending_projects_target.is_none());
    }

    #[test]
    fn background_projects_refresh_does_not_skip_when_same_project_has_new_target_conversation() {
        let mut state = ChatViewState::default();
        state.selected_project_id = Some("proj-a".to_string());
        state.selected_conversation_id = Some("conv-1".to_string());

        let _req1 = state.begin_projects_load(
            Some("proj-a".to_string()),
            Some("conv-2".to_string()),
            true,
        );
        let req2 = state.begin_projects_load(None, None, false);

        let action = state.resolve_projects_loaded(
            Some("prof-1"),
            "prof-1",
            req2,
            Some(("proj-a", Some("conv-2"))),
            Ok(vec![make_project("proj-a")]),
        );
        assert_eq!(
            action,
            ProjectsLoadedAction::SelectProject {
                project_id: "proj-a".to_string(),
                target_conversation_id: Some("conv-2".to_string()),
            }
        );
    }

    #[test]
    fn background_projects_refresh_is_noop_when_same_project_and_conversation_already_loaded() {
        let mut state = ChatViewState::default();
        state.selected_project_id = Some("proj-a".to_string());
        state.selected_conversation_id = Some("conv-1".to_string());

        let req = state.begin_projects_load(None, None, false);
        let action = state.resolve_projects_loaded(
            Some("prof-1"),
            "prof-1",
            req,
            Some(("proj-a", Some("conv-1"))),
            Ok(vec![make_project("proj-a")]),
        );
        assert_eq!(action, ProjectsLoadedAction::None);
    }

    #[test]
    fn leaving_chat_clears_pending_navigation_so_projects_load_does_not_reselect() {
        let mut state = ChatViewState::default();
        let req = state.begin_projects_load(
            Some("proj-a".to_string()),
            Some("conv-2".to_string()),
            true,
        );
        state.clear_pending_navigation();

        let action = state.resolve_projects_loaded(
            Some("prof-1"),
            "prof-1",
            req,
            None,
            Ok(vec![make_project("proj-a")]),
        );
        assert_eq!(action, ProjectsLoadedAction::None);
        assert_eq!(state.projects.len(), 1);
    }

    #[test]
    fn background_conversations_refresh_preserves_pending_conversation_target() {
        let mut state = ChatViewState::default();
        state.selected_project_id = Some("proj-a".to_string());
        state.selected_conversation_id = Some("conv-1".to_string());

        // 1. Navigating to conv-2 within proj-a.
        let req1 = state.begin_conversations_load(Some("conv-2".to_string()));
        // 2. TopicsUpdated triggers background conversations refresh without target.
        let req2 = state.begin_conversations_load(None);

        // 3. Stale first response is ignored.
        let stale = state.resolve_conversations_loaded(
            Some("prof-1"),
            "prof-1",
            "proj-a",
            req1,
            true,
            Ok(vec![
                make_conversation("conv-1", "proj-a"),
                make_conversation("conv-2", "proj-a"),
            ]),
        );
        assert_eq!(stale, ConversationsLoadedAction::Ignore);

        // 4. Latest response still selects conv-2 instead of falling back to conv-1.
        let action = state.resolve_conversations_loaded(
            Some("prof-1"),
            "prof-1",
            "proj-a",
            req2,
            true,
            Ok(vec![
                make_conversation("conv-1", "proj-a"),
                make_conversation("conv-2", "proj-a"),
            ]),
        );
        assert_eq!(
            action,
            ConversationsLoadedAction::SelectConversation("conv-2".to_string())
        );
        assert!(state.pending_conversation_target.is_none());
    }
}
