use crate::clarify_card::{
    ClarifyTarget, ClarifyUiState, render_clarify_card, render_clarify_pending_card,
    resolve_global_clarify_mode,
};
use crate::context_menu::{
    CodeBlockMenuContext, ConversationMenuTarget, TextInputTarget, build_chat_message_menu_items,
    build_conversation_item_menu_items, with_text_input_context_menu,
};
use crate::shell::{DesktopShell, ProjectTab, SettingsCallback, ShellAsyncEvent};
use crate::theme::TpTheme;
use crate::ui::{PillTone, format_relative_time, pill_badge, text_badge_size, text_secondary_size};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{
    Disableable as _, Icon, IconName, InteractiveElementExt as _, Sizable as _, StyledExt as _,
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, relative, rems,
};
use std::collections::HashSet;
use std::time::Duration;
use tokio::task::AbortHandle;
use tp_core::{
    CHAT_BUBBLE_MAX_WIDTH_RATIO, CHAT_FALLBACK_POLL_DELAY_MS, CHAT_RECONNECT_DELAY_MS,
    ChatLiveTurn, ChatStreamConnection, ChatToolStatus, GLOBAL_CHAT_EXAMPLES,
    GLOBAL_CHAT_MAX_TEXT, GlobalChatConversation, GlobalChatMessagesResponse,
    GlobalChatStreamEvent, GlobalChatStreamDone, MarkdownSegment, ProjectDraft, RequestSlot,
    RequestToken, apply_done_to_global_thread, apply_global_stream_event_to_live_turn,
    canonical_draft_key, parse_clarify_blocks, parse_clarify_blocks_with_streaming,
    parse_markdown_segments, parse_project_draft_blocks,
    resolve_deleted_global_conversation_fallback, resolve_global_draft, summarize_project_draft,
    upsert_global_conversation,
};

const GLOBAL_CHAT_SIDEBAR_WIDTH: f32 = 256.0;
const GLOBAL_CHAT_IDLE_POLL_MS: u64 = 10_000;

fn source_label_ko(source: &str) -> &'static str {
    match source {
        "github" => "GitHub 이슈",
        "asana" => "Asana",
        "notion" => "Notion",
        "none" => "없음",
        _ => "기타",
    }
}

pub struct GlobalChatViewState {
    pub conversations: Vec<GlobalChatConversation>,
    pub conversations_loaded: bool,
    pub list_req: RequestSlot<()>,
    pub list_error: Option<String>,
    pub creating: bool,

    pub selected_id: Option<String>,
    pub thread: Option<GlobalChatMessagesResponse>,
    pub thread_req: RequestSlot<()>,
    pub thread_error: Option<String>,
    pub action_error: Option<String>,

    pub sending: bool,
    pub stopping: bool,
    pub pending_user_text: Option<String>,

    pub live_turn: Option<ChatLiveTurn>,
    pub stream_slot: RequestSlot<()>,
    pub stream_abort: Option<AbortHandle>,
    pub poll_abort: Option<AbortHandle>,

    pub renaming_id: Option<String>,
    pub confirm_delete_id: Option<String>,
    pub expanded_draft_json: HashSet<String>,

    pub saved_project_banner: Option<(String, String)>,
    pub timeline_scroll: ScrollHandle,
    pub clarify_ui: ClarifyUiState,
}

impl Default for GlobalChatViewState {
    fn default() -> Self {
        Self {
            conversations: Vec::new(),
            conversations_loaded: false,
            list_req: RequestSlot::default(),
            list_error: None,
            creating: false,
            selected_id: None,
            thread: None,
            thread_req: RequestSlot::default(),
            thread_error: None,
            action_error: None,
            sending: false,
            stopping: false,
            pending_user_text: None,
            live_turn: None,
            stream_slot: RequestSlot::default(),
            stream_abort: None,
            poll_abort: None,
            renaming_id: None,
            confirm_delete_id: None,
            expanded_draft_json: HashSet::new(),
            saved_project_banner: None,
            timeline_scroll: ScrollHandle::new(),
            clarify_ui: ClarifyUiState::default(),
        }
    }
}

impl Drop for GlobalChatViewState {
    fn drop(&mut self) {
        self.abort_stream();
        self.abort_poll();
    }
}

impl GlobalChatViewState {
    pub fn abort_stream(&mut self) {
        self.stream_slot.invalidate();
        if let Some(handle) = self.stream_abort.take() {
            handle.abort();
        }
    }

    pub fn abort_poll(&mut self) {
        if let Some(handle) = self.poll_abort.take() {
            handle.abort();
        }
    }

    pub fn apply_stream_done(
        &mut self,
        stream_token: RequestToken,
        conversation_id: &str,
        done: &GlobalChatStreamDone,
    ) -> bool {
        if !self.stream_slot.is_current(stream_token) {
            return false;
        }
        self.stream_slot.finish(stream_token);
        self.stream_abort = None;
        self.abort_poll();
        // Invalidate any pre-done thread snapshot request so a late `busy: Some(...)`
        // response cannot overwrite the completed turn or reconnect the stream.
        self.thread_req.invalidate();
        self.live_turn = None;
        self.stopping = false;
        if let Some(thread) = self.thread.as_mut().filter(|t| t.chat.id == conversation_id) {
            apply_done_to_global_thread(thread, done);
            let chat_copy = thread.chat.clone();
            self.conversations = upsert_global_conversation(&self.conversations, chat_copy);
        }
        self.clarify_ui.clear_custom_inputs();
        self.scroll_to_bottom();
        true
    }

    pub fn is_active_clarify_card_key(&self, card_key: &str) -> bool {
        if self.sending
            || self.is_busy()
            || self.live_turn.is_some()
            || self.pending_user_text.is_some()
            || self.stopping
        {
            return false;
        }
        let Some(thread) = self.active_thread() else {
            return false;
        };
        let Some(last) = thread.messages.last() else {
            return false;
        };
        if last.role != "assistant" || last.failed || last.text.is_none() {
            return false;
        }
        let conv_scope = self.selected_id.as_deref().unwrap_or("none");
        let prefix = format!("global:{conv_scope}:{}:", last.id);
        card_key.starts_with(&prefix)
    }

    pub fn active_thread(&self) -> Option<&GlobalChatMessagesResponse> {
        let sel = self.selected_id.as_deref()?;
        self.thread.as_ref().filter(|t| t.chat.id == sel)
    }

    pub fn active_draft(&self) -> Option<ProjectDraft> {
        let thread = self.active_thread()?;
        resolve_global_draft(thread.draft.as_ref(), &thread.messages)
    }

    pub fn is_busy(&self) -> bool {
        self.active_thread().is_some_and(|t| t.busy.is_some())
    }

    pub fn reset_for_profile_switch(&mut self) {
        self.abort_stream();
        self.abort_poll();
        self.list_req.invalidate();
        self.thread_req.invalidate();
        self.conversations.clear();
        self.conversations_loaded = false;
        self.list_error = None;
        self.creating = false;
        self.selected_id = None;
        self.thread = None;
        self.thread_error = None;
        self.action_error = None;
        self.sending = false;
        self.stopping = false;
        self.pending_user_text = None;
        self.live_turn = None;
        self.renaming_id = None;
        self.confirm_delete_id = None;
        self.expanded_draft_json.clear();
        self.saved_project_banner = None;
        self.clarify_ui.reset();
    }

    pub fn leave_view(&mut self) {
        self.abort_stream();
        self.abort_poll();
    }

    pub fn scroll_to_bottom(&self) {
        self.timeline_scroll.scroll_to_bottom();
    }
}

// ---------------------------------------------------------------------------
// DesktopShell actions for Global Chat (#chat)
// ---------------------------------------------------------------------------

impl DesktopShell {
    pub(crate) fn ensure_global_chat_loaded(
        &mut self,
        conversation_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let target_id = conversation_id.filter(|s| !s.trim().is_empty());
        let needs_thread = if let Some(ref cid) = target_id {
            let changed = self.global_chat_state.selected_id.as_deref() != Some(cid.as_str());
            if changed {
                self.global_chat_state.abort_stream();
                self.global_chat_state.abort_poll();
                self.global_chat_state.selected_id = Some(cid.clone());
                self.global_chat_state.thread = None;
                self.global_chat_state.live_turn = None;
                self.global_chat_state.thread_error = None;
                self.global_chat_state.action_error = None;
                self.global_chat_state.pending_user_text = None;
                self.global_chat_state.stopping = false;
                self.global_chat_state.confirm_delete_id = None;
                self.global_chat_state.expanded_draft_json.clear();
                self.global_chat_state.clarify_ui.reset();
                self.global_chat_state.saved_project_banner = None;
            }
            changed || self.global_chat_state.active_thread().is_none()
        } else {
            false
        };

        self.load_global_chat_conversations(cx);
        if needs_thread && let Some(cid) = target_id {
            self.load_global_chat_messages(cid, cx);
        } else if let Some(cid) = self.global_chat_state.selected_id.clone() {
            self.load_global_chat_messages(cid, cx);
        }
    }

    pub(crate) fn refresh_global_chat_on_topic_update(&mut self, cx: &mut Context<Self>) {
        self.load_global_chat_conversations(cx);
        if !self.global_chat_state.sending
            && let Some(cid) = self.global_chat_state.selected_id.clone()
            && self.global_chat_state.stream_abort.is_none()
            && !self.global_chat_state.stream_slot.is_in_flight()
        {
            self.load_global_chat_messages(cid, cx);
        }
    }

    pub(crate) fn load_global_chat_conversations(&mut self, _cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_token = self.global_chat_state.list_req.begin();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_global_chat_conversations().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    if this.global_chat_state.list_req.finish(req_token).is_none() {
                        return;
                    }
                    match res {
                        Ok(resp) => {
                            this.global_chat_state.list_error = None;
                            this.global_chat_state.conversations_loaded = true;
                            this.global_chat_state.conversations = resp.conversations;

                            let selected_now = this
                                .global_chat_state
                                .selected_id
                                .clone()
                                .unwrap_or_default();
                            if let Some(fallback) = resolve_deleted_global_conversation_fallback(
                                &this.global_chat_state.conversations,
                                &selected_now,
                            ) {
                                let next = (!fallback.is_empty()).then_some(fallback);
                                this.global_chat_state.abort_stream();
                                this.global_chat_state.abort_poll();
                                this.global_chat_state.thread_req.invalidate();
                                this.global_chat_state.selected_id = next.clone();
                                this.global_chat_state.thread = None;
                                this.global_chat_state.live_turn = None;
                                this.global_chat_state.clarify_ui.reset();
                                if let Some(cid) = next {
                                    this.load_global_chat_messages(cid, cx);
                                }
                            } else if this.global_chat_state.selected_id.is_none()
                                && let Some(first) = this
                                    .global_chat_state
                                    .conversations
                                    .first()
                                    .map(|c| c.id.clone())
                            {
                                this.global_chat_state.selected_id = Some(first.clone());
                                this.load_global_chat_messages(first, cx);
                            }
                        }
                        Err(e) => {
                            this.global_chat_state.list_error = Some(e.to_string());
                        }
                    }
                    cx.notify();
                }),
            )));
        });
    }

    pub(crate) fn select_global_chat_conversation(
        &mut self,
        conversation_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.global_chat_state.selected_id.as_deref() == Some(conversation_id.as_str()) {
            return;
        }
        self.global_chat_state.abort_stream();
        self.global_chat_state.abort_poll();
        self.global_chat_state.selected_id = Some(conversation_id.clone());
        self.global_chat_state.thread = None;
        self.global_chat_state.thread_error = None;
        self.global_chat_state.action_error = None;
        self.global_chat_state.live_turn = None;
        self.global_chat_state.pending_user_text = None;
        self.global_chat_state.stopping = false;
        self.global_chat_state.confirm_delete_id = None;
        self.global_chat_state.saved_project_banner = None;
        self.global_chat_state.expanded_draft_json.clear();
        self.global_chat_state.clarify_ui.reset();
        self.route = crate::shell::NavRoute::GlobalChat {
            conversation_id: Some(conversation_id.clone()),
        };
        self.load_global_chat_messages(conversation_id, cx);
        cx.notify();
    }

    pub(crate) fn load_global_chat_messages(
        &mut self,
        conversation_id: String,
        _cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_token = self.global_chat_state.thread_req.begin();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_global_chat_messages(&conversation_id).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    if this.global_chat_state.thread_req.finish(req_token).is_none() {
                        return;
                    }
                    if this.global_chat_state.selected_id.as_deref()
                        != Some(conversation_id.as_str())
                    {
                        return;
                    }
                    match res {
                        Ok(thread) => {
                            let is_busy = thread.busy.is_some();
                            let active_turn = thread.busy.as_ref().and_then(|b| b.turn).or_else(|| {
                                thread
                                    .messages
                                    .iter()
                                    .rev()
                                    .find(|m| m.role == "assistant" && m.text.is_none())
                                    .map(|m| m.id)
                            });
                            let chat_summary = thread.chat.clone();
                            this.global_chat_state.thread_error = None;
                            // Update in-place to avoid jumping the selected conversation to the top on read/poll.
                            if let Some(existing) = this
                                .global_chat_state
                                .conversations
                                .iter_mut()
                                .find(|c| c.id == chat_summary.id)
                            {
                                *existing = chat_summary;
                            } else {
                                this.global_chat_state.conversations = upsert_global_conversation(
                                    &this.global_chat_state.conversations,
                                    chat_summary,
                                );
                            }
                            this.global_chat_state.thread = Some(thread);
                            if !is_busy {
                                this.global_chat_state.abort_stream();
                                this.global_chat_state.live_turn = None;
                                this.global_chat_state.stopping = false;
                                if matches!(
                                    this.route,
                                    crate::shell::NavRoute::GlobalChat { .. }
                                ) {
                                    this.schedule_global_chat_poll(
                                        conversation_id,
                                        GLOBAL_CHAT_IDLE_POLL_MS,
                                        cx,
                                    );
                                }
                            } else {
                                if let Some(live) = this.global_chat_state.live_turn.as_mut() {
                                    let busy_ref = this
                                        .global_chat_state
                                        .thread
                                        .as_ref()
                                        .and_then(|t| t.busy.as_ref());
                                    live.apply_busy_snapshot(busy_ref, Some("assistant"));
                                } else {
                                    let busy_ref = this
                                        .global_chat_state
                                        .thread
                                        .as_ref()
                                        .and_then(|t| t.busy.as_ref());
                                    this.global_chat_state.live_turn =
                                        Some(ChatLiveTurn::from_busy(busy_ref, Some("assistant")));
                                }
                                if !this.global_chat_state.stream_slot.is_in_flight()
                                    && matches!(
                                        this.route,
                                        crate::shell::NavRoute::GlobalChat { .. }
                                    )
                                {
                                    let conn = this
                                        .global_chat_state
                                        .live_turn
                                        .as_ref()
                                        .map(|l| l.connection);
                                    if conn == Some(ChatStreamConnection::Fallback) {
                                        this.schedule_global_chat_poll(
                                            conversation_id,
                                            CHAT_FALLBACK_POLL_DELAY_MS,
                                            cx,
                                        );
                                    } else {
                                        let delay = if conn == Some(ChatStreamConnection::Reconnecting)
                                        {
                                            CHAT_RECONNECT_DELAY_MS
                                        } else {
                                            0
                                        };
                                        this.start_global_chat_stream(
                                            conversation_id,
                                            active_turn,
                                            delay,
                                            cx,
                                        );
                                    }
                                }
                            }
                            this.global_chat_state.scroll_to_bottom();
                        }
                        Err(e) => {
                            this.global_chat_state.thread_error = Some(e.to_string());
                        }
                    }
                    cx.notify();
                }),
            )));
        });
    }

    pub(crate) fn create_global_chat_conversation(&mut self, cx: &mut Context<Self>) {
        if self.global_chat_state.creating {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_chat_state.creating = true;
        self.global_chat_state.action_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.create_global_chat(None).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    this.global_chat_state.creating = false;
                    match res {
                        Ok(created) => {
                            let new_id = created.id.clone();
                            this.global_chat_state.conversations = upsert_global_conversation(
                                &this.global_chat_state.conversations,
                                created.chat.clone(),
                            );
                            if matches!(this.route, crate::shell::NavRoute::GlobalChat { .. }) {
                                this.global_chat_state.abort_stream();
                                this.global_chat_state.abort_poll();
                                this.global_chat_state.thread_req.invalidate();
                                this.global_chat_state.selected_id = Some(new_id.clone());
                                this.global_chat_state.thread = Some(GlobalChatMessagesResponse {
                                    chat: created.chat,
                                    messages: Vec::new(),
                                    draft: created.draft,
                                    busy: None,
                                });
                                this.global_chat_state.live_turn = None;
                                this.global_chat_state.saved_project_banner = None;
                                this.global_chat_state.thread_error = None;
                                this.global_chat_state.expanded_draft_json.clear();
                                this.global_chat_state.clarify_ui.reset();
                                this.route = crate::shell::NavRoute::GlobalChat {
                                    conversation_id: Some(new_id),
                                };
                            }
                        }
                        Err(e) => {
                            this.global_chat_state.action_error = Some(e.to_string());
                        }
                    }
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn submit_global_chat_composer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.global_chat_composer_input.read(cx).value().to_string();
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.send_global_chat_text(trimmed, window, cx);
    }

    pub(crate) fn send_global_chat_text(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send_global_chat_text_inner(text, true, window, cx);
    }

    pub(crate) fn send_global_chat_clarify_answer(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send_global_chat_text_inner(text, false, window, cx);
    }

    fn send_global_chat_text_inner(
        &mut self,
        text: String,
        clear_composer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.global_chat_state.sending
            || self.global_chat_state.is_busy()
            || self.global_chat_state.live_turn.is_some()
            || self.global_chat_state.stopping
            || self.global_chat_state.pending_user_text.is_some()
        {
            return;
        }
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if trimmed.chars().count() > GLOBAL_CHAT_MAX_TEXT {
            self.global_chat_state.action_error = Some(format!(
                "메시지는 최대 {GLOBAL_CHAT_MAX_TEXT}자까지 입력할 수 있어요."
            ));
            cx.notify();
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };

        if clear_composer {
            self.global_chat_composer_input
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.global_chat_state.sending = true;
        self.global_chat_state.pending_user_text = Some(trimmed.clone());
        self.global_chat_state.action_error = None;
        self.global_chat_state.scroll_to_bottom();

        let existing_id = self.global_chat_state.selected_id.clone();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let conv_id = match existing_id {
                Some(id) if !id.is_empty() => id,
                _ => match client.create_global_chat(None).await {
                    Ok(created) => created.id,
                    Err(e) => {
                        let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                            Box::new(move |this, cx| {
                                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                                    return;
                                }
                                this.global_chat_state.sending = false;
                                this.global_chat_state.pending_user_text = None;
                                this.global_chat_state.action_error = Some(e.to_string());
                                cx.notify();
                            }),
                        )));
                        return;
                    }
                },
            };

            let send_res = client.send_global_chat_message(&conv_id, &trimmed).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    this.global_chat_state.sending = false;
                    this.global_chat_state.pending_user_text = None;
                    match send_res {
                        Ok(resp) => {
                            let on_global_chat =
                                matches!(this.route, crate::shell::NavRoute::GlobalChat { .. });
                            let still_targeted = match this.global_chat_state.selected_id.as_deref()
                            {
                                None => true,
                                Some(sel) => sel == conv_id.as_str(),
                            };
                            this.load_global_chat_conversations(cx);
                            if on_global_chat && still_targeted {
                                this.global_chat_state.selected_id = Some(conv_id.clone());
                                this.route = crate::shell::NavRoute::GlobalChat {
                                    conversation_id: Some(conv_id.clone()),
                                };
                                this.load_global_chat_messages(conv_id.clone(), cx);
                                this.start_global_chat_stream(conv_id, Some(resp.turn), 0, cx);
                            }
                        }
                        Err(e) => {
                            this.global_chat_state.action_error = Some(e.to_string());
                        }
                    }
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn stop_global_chat_turn(&mut self, cx: &mut Context<Self>) {
        if self.global_chat_state.stopping {
            return;
        }
        let Some(conv_id) = self.global_chat_state.selected_id.clone() else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_chat_state.stopping = true;
        self.global_chat_state.action_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.stop_global_chat(&conv_id).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    this.global_chat_state.stopping = false;
                    match res {
                        Ok(resp) => {
                            this.global_chat_state.conversations = upsert_global_conversation(
                                &this.global_chat_state.conversations,
                                resp.chat,
                            );
                            if this.global_chat_state.selected_id.as_deref()
                                == Some(conv_id.as_str())
                            {
                                this.global_chat_state.abort_stream();
                                this.global_chat_state.live_turn = None;
                                this.load_global_chat_messages(conv_id, cx);
                            }
                        }
                        Err(e) => {
                            this.global_chat_state.action_error = Some(e.to_string());
                        }
                    }
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn start_global_chat_rename(
        &mut self,
        conv_id: String,
        current_title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.global_chat_state.renaming_id = Some(conv_id);
        self.global_chat_state.confirm_delete_id = None;
        self.global_chat_rename_input
            .update(cx, |s, cx| {
                s.set_value(current_title, window, cx);
                s.focus(window, cx);
            });
        cx.notify();
    }

    pub(crate) fn cancel_global_chat_rename(&mut self, cx: &mut Context<Self>) {
        self.global_chat_state.renaming_id = None;
        cx.notify();
    }

    pub(crate) fn commit_global_chat_rename(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(conv_id) = self.global_chat_state.renaming_id.clone() else {
            return;
        };
        let title = self
            .global_chat_rename_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if title.is_empty() {
            self.global_chat_state.renaming_id = None;
            cx.notify();
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_chat_state.renaming_id = None;
        self.global_chat_state.action_error = None;
        let _ = window;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.rename_global_chat(&conv_id, &title).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    match res {
                        Ok(resp) => {
                            if let Some(t) = this
                                .global_chat_state
                                .thread
                                .as_mut()
                                .filter(|t| t.chat.id == conv_id)
                            {
                                t.chat.title = resp.chat.title.clone();
                            }
                            this.global_chat_state.conversations = upsert_global_conversation(
                                &this.global_chat_state.conversations,
                                resp.chat,
                            );
                        }
                        Err(e) => {
                            this.global_chat_state.action_error = Some(e.to_string());
                        }
                    }
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn delete_global_chat_conversation(
        &mut self,
        conv_id: String,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_chat_state.confirm_delete_id = None;
        self.global_chat_state.action_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.delete_global_chat(&conv_id).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    match res {
                        Ok(_) => {
                            this.global_chat_state
                                .conversations
                                .retain(|c| c.id != conv_id);
                            if this.global_chat_state.selected_id.as_deref()
                                == Some(conv_id.as_str())
                            {
                                this.global_chat_state.abort_stream();
                                this.global_chat_state.abort_poll();
                                this.global_chat_state.thread_req.invalidate();
                                let next_id = this
                                    .global_chat_state
                                    .conversations
                                    .first()
                                    .map(|c| c.id.clone());
                                this.global_chat_state.selected_id = next_id.clone();
                                this.global_chat_state.thread = None;
                                this.global_chat_state.live_turn = None;
                                this.global_chat_state.saved_project_banner = None;
                                this.global_chat_state.clarify_ui.reset();
                                if matches!(this.route, crate::shell::NavRoute::GlobalChat { .. }) {
                                    this.route = crate::shell::NavRoute::GlobalChat {
                                        conversation_id: next_id.clone(),
                                    };
                                    if let Some(cid) = next_id {
                                        this.load_global_chat_messages(cid, cx);
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            this.global_chat_state.action_error = Some(e.to_string());
                        }
                    }
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn start_global_chat_stream(
        &mut self,
        conv_id: String,
        turn: Option<i64>,
        delay_ms: u64,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_chat_state.abort_stream();
        self.global_chat_state.abort_poll();
        let stream_token = self.global_chat_state.stream_slot.begin();
        if self.global_chat_state.live_turn.is_none() {
            let busy_ref = self
                .global_chat_state
                .active_thread()
                .and_then(|t| t.busy.as_ref());
            self.global_chat_state.live_turn =
                Some(ChatLiveTurn::from_busy(busy_ref, Some("assistant")));
        }

        let tx = self.event_tx.clone();
        let conv_for_task = conv_id.clone();
        let handle = self.runtime.spawn(async move {
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
            let Ok(mut stream) = client
                .connect_global_chat_stream(&conv_for_task, turn)
                .await
            else {
                let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                    Box::new(move |this, cx| {
                        if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                            return;
                        }
                        if !this.global_chat_state.stream_slot.is_current(stream_token) {
                            return;
                        }
                        this.global_chat_state.stream_slot.finish(stream_token);
                        this.global_chat_state.stream_abort = None;
                        if let Some(live) = this.global_chat_state.live_turn.as_mut() {
                            live.record_disconnect();
                        }
                        if this.global_chat_state.is_busy()
                            && matches!(
                                this.route,
                                crate::shell::NavRoute::GlobalChat { .. }
                            )
                        {
                            this.schedule_global_chat_poll(
                                conv_for_task,
                                CHAT_FALLBACK_POLL_DELAY_MS,
                                cx,
                            );
                        }
                        cx.notify();
                    }),
                )));
                return;
            };

            while let Some(item) = stream.next_event().await {
                match item {
                    Ok(ev) => {
                        let is_done = matches!(ev, GlobalChatStreamEvent::Done(_));
                        let pid = profile_id.clone();
                        let cid = conv_for_task.clone();
                        let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                            Box::new(move |this, cx| {
                                if this.active_profile_id.as_deref() != Some(pid.as_str()) {
                                    return;
                                }
                                if !this.global_chat_state.stream_slot.is_current(stream_token) {
                                    return;
                                }
                                match ev {
                                    GlobalChatStreamEvent::Done(done) => {
                                        if this.global_chat_state.apply_stream_done(
                                            stream_token,
                                            &cid,
                                            &done,
                                        ) {
                                            this.load_global_chat_messages(cid, cx);
                                            this.load_global_chat_conversations(cx);
                                        }
                                    }
                                    other => {
                                        let live = this
                                            .global_chat_state
                                            .live_turn
                                            .get_or_insert_with(ChatLiveTurn::default);
                                        if apply_global_stream_event_to_live_turn(live, &other) {
                                            this.global_chat_state.scroll_to_bottom();
                                        }
                                    }
                                }
                                cx.notify();
                            }),
                        )));
                        if is_done {
                            return;
                        }
                    }
                    Err(_) => {
                        break;
                    }
                }
            }

            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    if !this.global_chat_state.stream_slot.is_current(stream_token) {
                        return;
                    }
                    this.global_chat_state.stream_slot.finish(stream_token);
                    this.global_chat_state.stream_abort = None;
                    if let Some(live) = this.global_chat_state.live_turn.as_mut() {
                        live.record_disconnect();
                    }
                    if this.global_chat_state.is_busy()
                        && matches!(this.route, crate::shell::NavRoute::GlobalChat { .. })
                    {
                        this.schedule_global_chat_poll(
                            conv_for_task,
                            CHAT_FALLBACK_POLL_DELAY_MS,
                            cx,
                        );
                    }
                    cx.notify();
                }),
            )));
        });
        self.global_chat_state.stream_abort = Some(handle.abort_handle());
        cx.notify();
    }

    pub(crate) fn schedule_global_chat_poll(
        &mut self,
        conv_id: String,
        delay_ms: u64,
        _cx: &mut Context<Self>,
    ) {
        let Some(profile_id) = self.active_profile_id.clone() else {
            return;
        };
        self.global_chat_state.abort_poll();
        let tx = self.event_tx.clone();
        let handle = self.runtime.spawn(async move {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    this.global_chat_state.poll_abort = None;
                    if !matches!(this.route, crate::shell::NavRoute::GlobalChat { .. }) {
                        return;
                    }
                    if this.global_chat_state.selected_id.as_deref() == Some(conv_id.as_str()) {
                        this.load_global_chat_messages(conv_id, cx);
                    }
                }),
            )));
        });
        self.global_chat_state.poll_abort = Some(handle.abort_handle());
    }

    pub(crate) fn reconnect_global_chat_stream(&mut self, cx: &mut Context<Self>) {
        let Some(conv_id) = self.global_chat_state.selected_id.clone() else {
            return;
        };
        let turn = self
            .global_chat_state
            .active_thread()
            .and_then(|t| t.busy.as_ref())
            .and_then(|b| b.turn);
        if let Some(live) = self.global_chat_state.live_turn.as_mut() {
            live.retry_count = 0;
            live.connection = ChatStreamConnection::Connecting;
        }
        self.start_global_chat_stream(conv_id, turn, 0, cx);
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

pub fn render_global_chat_view(
    shell: &DesktopShell,
    composer_input: &Entity<TextareaState>,
    rename_input: &Entity<InputState>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let state = &shell.global_chat_state;
    let active_thread = state.active_thread();
    let active_draft = state.active_draft();
    let active_draft_key = canonical_draft_key(active_draft.as_ref());
    let is_busy = state.is_busy();
    let project_count = shell
        .chat_state
        .projects
        .iter()
        .filter(|p| !p.unsorted)
        .count();

    let sidebar = render_conversation_sidebar(shell, state, rename_input, &theme, cx);

    // Header
    let active_title = active_thread
        .map(|t| {
            if t.chat.title.trim().is_empty() {
                "전체 대화".to_string()
            } else {
                t.chat.title.clone()
            }
        })
        .unwrap_or_else(|| "전체 대화".to_string());
    let active_tool = active_thread.and_then(|t| t.chat.tool.as_deref());

    let mut header = h_flex()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .justify_between()
        .items_center()
        .gap_3()
        .px_5()
        .py_3()
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_base()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child(active_title),
                )
                .child(pill_badge(
                    format!("프로젝트 {project_count}개 읽기 전용"),
                    PillTone::Neutral,
                    &palette,
                    None,
                ))
                .when_some(active_tool, |row, tool| {
                    row.child(pill_badge(tool.to_string(), PillTone::Info, &palette, None))
                }),
        );

    let mut header_actions = h_flex().flex_shrink_0().gap_2().items_center();
    if is_busy {
        header_actions = header_actions.child(
            Button::new("global-chat-reconnect")
                .secondary()
                .small()
                .icon(IconName::RefreshCw)
                .label("재연결")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.reconnect_global_chat_stream(cx);
                })),
        );
    }
    if let Some(draft) = active_draft.clone() {
        let draft_for_btn = draft;
        header_actions = header_actions.child(
            Button::new("global-chat-open-draft")
                .primary()
                .small()
                .icon(IconName::Plus)
                .label("초안으로 프로젝트 생성")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_onboard_modal_with_draft(draft_for_btn.clone(), window, cx);
                })),
        );
    }
    header = header.child(header_actions);

    // Banners
    let mut main_col = v_flex()
        .flex_1()
        .h_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(palette.background)
        .child(header);

    if let Some((saved_pid, saved_name)) = state.saved_project_banner.clone() {
        let pid_chat = saved_pid.clone();
        let pid_settings = saved_pid.clone();
        let display_name = shell
            .chat_state
            .projects
            .iter()
            .find(|p| p.id == saved_pid)
            .map(|p| p.name.clone())
            .unwrap_or(saved_name);
        main_col = main_col.child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .justify_between()
                .items_center()
                .gap_3()
                .px_5()
                .py_2p5()
                .bg(palette.success.s50)
                .border_b_1()
                .border_color(palette.success.s200)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .text_sm()
                        .text_color(palette.success.s800)
                        .child(Icon::new(IconName::CircleCheck).flex_shrink_0().size(rems(1.0)))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(format!("'{display_name}' 프로젝트를 생성했어요.")),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_2()
                        .items_center()
                        .child(
                            Button::new("global-chat-saved-open-chat")
                                .primary()
                                .small()
                                .label("프로젝트 채팅 열기")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_project(
                                        pid_chat.clone(),
                                        ProjectTab::Chat,
                                        None,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("global-chat-saved-open-settings")
                                .secondary()
                                .small()
                                .label("설정 열기")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_project(
                                        pid_settings.clone(),
                                        ProjectTab::Settings,
                                        None,
                                        cx,
                                    );
                                })),
                        ),
                ),
        );
    }

    if let Some(err) = state.action_error.as_deref().or(state.thread_error.as_deref()) {
        main_col = main_col.child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .px_5()
                .py_2()
                .bg(palette.danger.s50)
                .border_b_1()
                .border_color(palette.danger.s200)
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(div().flex_1().min_w_0().child(err.to_string())),
        );
    }

    // Timeline
    let messages = active_thread.map(|t| t.messages.as_slice()).unwrap_or(&[]);
    let is_loading_thread = state.selected_id.is_some()
        && active_thread.is_none()
        && state.thread_req.is_in_flight();
    let show_empty = !is_loading_thread
        && messages.is_empty()
        && state.pending_user_text.is_none()
        && !is_busy;

    let mut timeline_inner = v_flex()
        .w_full()
        .min_w_0()
        .flex_none()
        .h_auto()
        .min_h_full()
        .max_w(px(900.))
        .mx_auto()
        .gap_3()
        .p_5()
        .when(show_empty || is_loading_thread, |col| col.justify_center());

    if is_loading_thread {
        timeline_inner = timeline_inner.child(
            div()
                .py_10()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("대화를 불러오는 중…"),
        );
    } else if show_empty {
        timeline_inner = timeline_inner.child(render_empty_state(&theme, cx));
    } else {
        let last_msg_id = messages.last().map(|m| m.id);
        let msg_count = messages.len();
        let is_busy_or_sending = state.sending
            || is_busy
            || state.live_turn.is_some()
            || state.pending_user_text.is_some()
            || state.stopping;
        let conv_scope = state.selected_id.as_deref().unwrap_or("none");
        for (msg_idx, msg) in messages.iter().enumerate() {
            if msg.role == "user" {
                timeline_inner = timeline_inner.child(render_user_bubble(
                    msg.text.as_deref().unwrap_or(""),
                    &theme,
                    cx,
                ));
            } else if msg.text.is_none() {
                if let Some(live) = state.live_turn.as_ref() {
                    timeline_inner = timeline_inner.child(render_global_live_bubble(
                        live,
                        state.stopping,
                        &theme,
                        cx,
                    ));
                }
            } else {
                let is_last_message =
                    msg_idx + 1 == msg_count && last_msg_id == Some(msg.id);
                timeline_inner = timeline_inner.child(render_assistant_bubble(
                    conv_scope,
                    msg.id,
                    &msg.role,
                    msg.text.as_deref().unwrap_or(""),
                    msg.agent.as_deref(),
                    msg.finished_at.as_deref().unwrap_or(&msg.ts),
                    msg.failed,
                    is_last_message,
                    is_busy_or_sending,
                    &active_draft_key,
                    &state.expanded_draft_json,
                    &state.clarify_ui,
                    &theme,
                    cx,
                ));
            }
        }
        if let Some(pending_text) = state.pending_user_text.as_deref() {
            timeline_inner = timeline_inner.child(render_user_bubble(pending_text, &theme, cx));
        }
        if is_busy
            && !messages.iter().any(|m| m.role == "assistant" && m.text.is_none())
            && let Some(live) = state.live_turn.as_ref()
        {
            timeline_inner =
                timeline_inner.child(render_global_live_bubble(live, state.stopping, &theme, cx));
        }
    }

    let timeline_scroll_area = div()
        .id("global-chat-timeline")
        .size_full()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .overflow_y_scroll()
        .track_scroll(&state.timeline_scroll)
        .lock_scroll_axis()
        .child(timeline_inner);

    let timeline = div()
        .relative()
        .w_full()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(timeline_scroll_area)
        .vertical_scrollbar(&state.timeline_scroll);

    main_col = main_col.child(timeline);

    // Composer bar
    let composer_bar = h_flex()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .gap_2()
        .items_end()
        .px_5()
        .py_3()
        .border_t_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .child(
            div().flex_1().min_w_0().overflow_hidden().child(
                with_text_input_context_menu(
                    TextInputTarget::GlobalChatComposer,
                    Textarea::new(composer_input)
                        .w_full()
                        .min_w_0()
                        .max_h(px(140.))
                        .disabled(state.sending || is_busy),
                    cx,
                ),
            ),
        )
        .child(if is_busy {
            Button::new("global-chat-stop")
                .flex_shrink_0()
                .danger()
                .loading(state.stopping)
                .disabled(state.stopping)
                .icon(IconName::SquareTerminal)
                .label("중지")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.stop_global_chat_turn(cx);
                }))
                .into_any_element()
        } else {
            Button::new("global-chat-send")
                .flex_shrink_0()
                .primary()
                .loading(state.sending)
                .disabled(state.sending)
                .icon(IconName::ArrowUp)
                .label("전송")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.submit_global_chat_composer(window, cx);
                }))
                .into_any_element()
        });

    main_col = main_col.child(composer_bar);

    h_flex()
        .items_stretch()
        .flex_1()
        .size_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .child(sidebar)
        .child(main_col)
        .into_any_element()
}

fn render_conversation_sidebar(
    _shell: &DesktopShell,
    state: &GlobalChatViewState,
    rename_input: &Entity<InputState>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let selected_id = state.selected_id.as_deref().unwrap_or("");

    let mut list = v_flex()
        .w_full()
        .min_w_0()
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .gap_1()
        .p_2();

    if let Some(err) = state.list_error.as_deref() {
        list = list.child(
            div()
                .px_2()
                .py_1()
                .text_size(text_badge_size())
                .text_color(palette.danger.s700)
                .child(err.to_string()),
        );
    }

    if !state.conversations_loaded {
        list = list.child(
            div()
                .px_2()
                .py_3()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("대화 목록을 불러오는 중…"),
        );
    } else if state.conversations.is_empty() {
        list = list.child(
            div()
                .px_2()
                .py_3()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("아직 대화가 없어요. 메시지를 보내거나 새 대화를 시작하세요."),
        );
    } else {
        for (idx, conv) in state.conversations.iter().enumerate() {
            let is_active = conv.id == selected_id;
            let is_renaming = state.renaming_id.as_deref() == Some(conv.id.as_str());
            let is_confirming_del = state.confirm_delete_id.as_deref() == Some(conv.id.as_str());
            let title = if conv.title.trim().is_empty() {
                "새 전역 대화".to_string()
            } else {
                conv.title.clone()
            };

            if is_renaming {
                list = list.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .items_center()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.primary_scale.s300)
                        .bg(palette.primary_scale.s50)
                        .p_1p5()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(with_text_input_context_menu(
                                    TextInputTarget::GlobalChatRename,
                                    Input::new(rename_input),
                                    cx,
                                )),
                        )
                        .child(
                            Button::new(("gchat-rename-save", idx))
                                .primary()
                                .small()
                                .icon(IconName::Check)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.commit_global_chat_rename(window, cx);
                                })),
                        )
                        .child(
                            Button::new(("gchat-rename-cancel", idx))
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_global_chat_rename(cx);
                                })),
                        ),
                );
                continue;
            }

            let cid_sel = conv.id.clone();
            let cid_ctx = conv.id.clone();
            let title_ctx = title.clone();
            let cid_ren = conv.id.clone();
            let title_ren = title.clone();
            let cid_del_req = conv.id.clone();
            let cid_del_go = conv.id.clone();
            let conv_busy = false;

            let mut item = v_flex()
                .id(("gchat-conv-item", idx))
                .gap_1()
                .rounded_lg()
                .border_1()
                .px_2p5()
                .py_2()
                .border_color(if is_active {
                    palette.primary_scale.s200
                } else {
                    palette.surface
                })
                .bg(if is_active {
                    palette.primary_scale.s50
                } else {
                    palette.surface
                })
                .hover(|s| if is_active { s } else { s.bg(palette.grey.s50) })
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        this.open_context_menu(
                            ev.position,
                            build_conversation_item_menu_items(
                                ConversationMenuTarget::GlobalChat,
                                &cid_ctx,
                                &title_ctx,
                                conv_busy,
                            ),
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_global_chat_conversation(cid_sel.clone(), cx);
                }))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1p5()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(text_secondary_size())
                                .font_semibold()
                                .text_color(if is_active {
                                    palette.primary_scale.s700
                                } else {
                                    palette.text_main
                                })
                                .child(title),
                        )
                        .when(conv.running, |r| {
                            r.child(pill_badge("답변 중", PillTone::Info, &palette, None))
                        })
                        .when(!conv.running && conv.draft.is_some(), |r| {
                            r.child(pill_badge("초안", PillTone::Success, &palette, None))
                        }),
                )
                .when_some(
                    conv.preview.as_deref().filter(|s| !s.trim().is_empty()),
                    |col, preview| {
                        col.child(
                            div()
                                .truncate()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(preview.to_string()),
                        )
                    },
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(format_relative_time(&conv.updated_at)),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .gap_0p5()
                                .items_center()
                                .child(
                                    Button::new(("gchat-ren-btn", idx))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Settings2)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.start_global_chat_rename(
                                                cid_ren.clone(),
                                                title_ren.clone(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(("gchat-del-btn", idx))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Delete)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.global_chat_state.confirm_delete_id =
                                                Some(cid_del_req.clone());
                                            cx.notify();
                                        })),
                                ),
                        ),
                );

            if is_confirming_del {
                item = item.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1p5()
                        .items_center()
                        .justify_between()
                        .pt_1()
                        .border_t_1()
                        .border_color(palette.border)
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.danger.s700)
                                .child("삭제할까요?"),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .gap_1()
                                .child(
                                    Button::new(("gchat-del-confirm", idx))
                                        .danger()
                                        .xsmall()
                                        .label("삭제")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.delete_global_chat_conversation(
                                                cid_del_go.clone(),
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(("gchat-del-cancel", idx))
                                        .secondary()
                                        .xsmall()
                                        .label("취소")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.global_chat_state.confirm_delete_id = None;
                                            cx.notify();
                                        })),
                                ),
                        ),
                );
            }

            list = list.child(item);
        }
    }

    v_flex()
        .w(px(GLOBAL_CHAT_SIDEBAR_WIDTH))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .overflow_hidden()
        .bg(palette.surface)
        .border_r_1()
        .border_color(palette.border)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .justify_between()
                .items_center()
                .gap_2()
                .px_3()
                .py_2p5()
                .border_b_1()
                .border_color(palette.border)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1p5()
                        .items_center()
                        .child(
                            Icon::new(IconName::SquareTerminal)
                                .size(rems(0.95))
                                .text_color(palette.primary),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("대화 목록"),
                        ),
                )
                .child(
                    Button::new("global-chat-new-btn")
                        .secondary()
                        .small()
                        .loading(state.creating)
                        .icon(IconName::Plus)
                        .label("새 대화")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.create_global_chat_conversation(cx);
                        })),
                ),
        )
        .child(list)
        .into_any_element()
}

fn render_empty_state(theme: &TpTheme, cx: &mut Context<DesktopShell>) -> AnyElement {
    let palette = theme.palette;
    v_flex()
        .w_full()
        .min_w_0()
        .gap_4()
        .items_center()
        .py_10()
        .child(
            Icon::new(IconName::SquareTerminal)
                .size(rems(2.2))
                .text_color(palette.primary),
        )
        .child(
            div()
                .text_lg()
                .font_bold()
                .text_color(palette.text_main)
                .child("전체 대화"),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .max_w(px(520.))
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child(
                    "등록된 모든 프로젝트와 레포를 읽기 전용으로 조회하며 질문하거나, 새 프로젝트·새 GitHub 레포 초안을 만들어 바로 온보딩할 수 있어요.",
                ),
        )
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .max_w(px(560.))
                .gap_2()
                .children(GLOBAL_CHAT_EXAMPLES.into_iter().enumerate().map(|(i, ex)| {
                    let prompt = ex.to_string();
                    div()
                        .id(("global-chat-example", i))
                        .w_full()
                        .min_w_0()
                        .cursor_pointer()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .px_4()
                        .py_2p5()
                        .text_sm()
                        .text_color(palette.text_main)
                        .hover(|s| s.border_color(palette.primary_scale.s300).bg(palette.primary_scale.s50))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.send_global_chat_text(prompt.clone(), window, cx);
                        }))
                        .child(ex)
                })),
        )
        .into_any_element()
}

fn render_user_bubble(
    text: &str,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let raw_md = text.to_string();
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .justify_end()
        .child(
            div()
                .min_w_0()
                .max_w(relative(CHAT_BUBBLE_MAX_WIDTH_RATIO))
                .rounded_xl()
                .bg(palette.primary)
                .text_color(palette.white)
                .px_4()
                .py_2p5()
                .text_sm()
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        this.open_context_menu(
                            ev.position,
                            build_chat_message_menu_items(&raw_md, None, false, false),
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .child(text.to_string()),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_assistant_bubble(
    conv_scope: &str,
    msg_id: i64,
    role: &str,
    text: &str,
    agent: Option<&str>,
    ts: &str,
    failed: bool,
    is_last_message: bool,
    is_busy_or_sending: bool,
    active_draft_key: &str,
    expanded_draft_json: &HashSet<String>,
    clarify_ui: &ClarifyUiState,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let clarify_parsed = (role == "assistant").then(|| parse_clarify_blocks(text));
    let draft_input = clarify_parsed
        .as_ref()
        .map(|p| p.display_markdown.as_str())
        .unwrap_or(text);
    let parsed = parse_project_draft_blocks(draft_input);
    let has_clarify = clarify_parsed.as_ref().is_some_and(|p| !p.blocks.is_empty());
    let body = if !parsed.display_markdown.is_empty() {
        parsed.display_markdown.as_str()
    } else if parsed.draft_blocks.is_empty() && !has_clarify {
        text
    } else {
        ""
    };

    let raw_md_card = text.to_string();
    let mut card = v_flex()
        .min_w_0()
        .max_w(relative(CHAT_BUBBLE_MAX_WIDTH_RATIO))
        .when(has_clarify, |c| c.w_full())
        .gap_2()
        .rounded_xl()
        .border_1()
        .border_color(if failed {
            palette.danger.s200
        } else {
            palette.border
        })
        .bg(palette.surface)
        .p_4()
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                this.open_context_menu(
                    ev.position,
                    build_chat_message_menu_items(&raw_md_card, None, false, false),
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        );

    if !body.is_empty() {
        let base_id = (msg_id.unsigned_abs() as usize).saturating_mul(100);
        for (seg_idx, seg) in parse_markdown_segments(body).into_iter().enumerate() {
            match seg {
                MarkdownSegment::Text(prose) => {
                    card = card.child(
                        div()
                            .min_w_0()
                            .text_sm()
                            .text_color(palette.text_main)
                            .child(
                                TextView::markdown(("gchat-md", base_id + seg_idx), prose)
                                    .selectable(true),
                            ),
                    );
                }
                MarkdownSegment::CodeBlock { language, code, .. } => {
                    let lang_label = language
                        .filter(|l| !l.trim().is_empty())
                        .unwrap_or_else(|| "code".to_string());
                    let ctx_code = code.clone();
                    let ctx_raw_md = text.to_string();
                    card = card.child(
                        v_flex()
                            .min_w_0()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.grey.s100)
                            .overflow_hidden()
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    this.open_context_menu(
                                        ev.position,
                                        build_chat_message_menu_items(
                                            &ctx_raw_md,
                                            Some(CodeBlockMenuContext {
                                                copy_key: None,
                                                code: ctx_code.clone(),
                                            }),
                                            false,
                                            false,
                                        ),
                                        window,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                }),
                            )
                            .child(
                                div()
                                    .px_3()
                                    .py_1()
                                    .border_b_1()
                                    .border_color(palette.border)
                                    .text_size(text_badge_size())
                                    .font_family(theme.typography.mono_family.clone())
                                    .text_color(palette.text_muted)
                                    .child(lang_label),
                            )
                            .child(
                                div()
                                    .p_3()
                                    .font_family(theme.typography.mono_family.clone())
                                    .text_size(text_secondary_size())
                                    .text_color(palette.text_main)
                                    .child(code),
                            ),
                    );
                }
            }
        }
    }

    for (block_idx, block) in parsed.draft_blocks.into_iter().enumerate() {
        let json_key = format!("{msg_id}:{block_idx}");
        let is_expanded = expanded_draft_json.contains(&json_key);
        let is_active_draft = block.valid
            && block.draft.as_ref().is_some_and(|d| {
                !active_draft_key.is_empty() && canonical_draft_key(Some(d)) == active_draft_key
            });
        let badge = if !block.valid {
            pill_badge("초안 형식 오류", PillTone::Warning, &palette, None)
        } else if is_active_draft {
            pill_badge("초안에 반영됨", PillTone::Success, &palette, None)
        } else if block.is_latest {
            pill_badge("최신 초안", PillTone::Info, &palette, None)
        } else {
            pill_badge("이전 초안", PillTone::Neutral, &palette, None)
        };

        let mut draft_card = v_flex()
            .gap_1p5()
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .bg(palette.grey.s50)
            .p_3()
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
                            .gap_1p5()
                            .items_center()
                            .child(badge)
                            .child(
                                div()
                                    .text_size(text_badge_size())
                                    .font_semibold()
                                    .text_color(palette.text_main)
                                    .child("project-draft"),
                            ),
                    )
                    .when_some(block.draft.clone().filter(|_| block.valid), |row, draft| {
                        let btn_label = if is_active_draft {
                            "이 초안으로 프로젝트 생성"
                        } else {
                            "이 초안 적용"
                        };
                        row.child(
                            Button::new((
                                "gchat-draft-open",
                                (msg_id.unsigned_abs() as usize) * 100 + block_idx,
                            ))
                            .secondary()
                            .small()
                            .icon(IconName::Plus)
                            .label(btn_label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_onboard_modal_with_draft(draft.clone(), window, cx);
                            })),
                        )
                    }),
            );

        if block.valid
            && let Some(ref draft) = block.draft
        {
            let summary = summarize_project_draft(draft);
            let source_text = draft.source.as_deref().map(source_label_ko);
            draft_card = draft_card.child(
                v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1p5()
                            .items_center()
                            .text_size(text_secondary_size())
                            .child(
                                div()
                                    .font_semibold()
                                    .text_color(palette.text_main)
                                    .child(summary.title),
                            )
                            .when_some(draft.id.as_deref(), |r, id| {
                                r.child(
                                    div()
                                        .font_family(theme.typography.mono_family.clone())
                                        .text_size(text_badge_size())
                                        .text_color(palette.text_muted)
                                        .child(format!("({id})")),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .flex_wrap()
                            .text_size(text_badge_size())
                            .text_color(palette.text_muted)
                            .when_some(source_text, |r, s| r.child(format!("소스: {s}")))
                            .child(format!("레포 {}개", summary.repo_count))
                            .when(summary.create_repo_count > 0, |r| {
                                r.child(
                                    div()
                                        .text_color(palette.primary_scale.s700)
                                        .child(format!(
                                            "새 GitHub 레포 {}개 생성 예정",
                                            summary.create_repo_count
                                        )),
                                )
                            }),
                    ),
            );
        } else if let Some(err) = block.error {
            draft_card = draft_card.child(
                div()
                    .text_size(text_badge_size())
                    .text_color(palette.warning.s800)
                    .child(err),
            );
        }

        let toggle_key = json_key.clone();
        draft_card = draft_card
            .child(
                Button::new((
                    "gchat-draft-json-toggle",
                    (msg_id.unsigned_abs() as usize) * 100 + block_idx,
                ))
                .ghost()
                .xsmall()
                .label(if is_expanded {
                    "초안 JSON 숨기기"
                } else {
                    "초안 JSON 보기"
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this
                        .global_chat_state
                        .expanded_draft_json
                        .remove(&toggle_key)
                    {
                        this.global_chat_state
                            .expanded_draft_json
                            .insert(toggle_key.clone());
                    }
                    cx.notify();
                })),
            )
            .when(is_expanded, |c| {
                c.child(
                    div()
                        .rounded_md()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .p_2()
                        .font_family(theme.typography.mono_family.clone())
                        .text_size(text_badge_size())
                        .text_color(palette.text_main)
                        .child(block.raw_json),
                )
            });

        card = card.child(draft_card);
    }

    if let Some(clarify_parsed) = clarify_parsed
        && !clarify_parsed.blocks.is_empty()
    {
        let clarify_mode =
            resolve_global_clarify_mode(is_last_message, failed, is_busy_or_sending);
        for (block_idx, block) in clarify_parsed.blocks.iter().enumerate() {
            let card_key = format!("global:{conv_scope}:{msg_id}:{block_idx}");
            card = card.child(render_clarify_card(
                ClarifyTarget::GlobalChat,
                &card_key,
                block,
                clarify_mode,
                clarify_ui,
                theme,
                cx,
            ));
        }
    }

    let meta_text = format!(
        "{} · {}{}",
        agent.unwrap_or("agent"),
        format_relative_time(ts),
        if failed { " · 중단됨" } else { "" }
    );
    card = card.child(
        div()
            .text_size(text_badge_size())
            .text_color(if failed {
                palette.danger.s700
            } else {
                palette.text_muted
            })
            .child(meta_text),
    );

    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .justify_start()
        .child(card)
        .into_any_element()
}

fn render_global_live_bubble(
    live: &ChatLiveTurn,
    stopping: bool,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let conn_tone = match live.connection {
        ChatStreamConnection::Live => PillTone::Success,
        ChatStreamConnection::Connecting | ChatStreamConnection::Reconnecting => PillTone::Info,
        ChatStreamConnection::Fallback => PillTone::Warning,
    };

    let live_raw_md = live.text.clone();
    let mut card = v_flex()
        .min_w_0()
        .max_w(relative(CHAT_BUBBLE_MAX_WIDTH_RATIO))
        .gap_2p5()
        .rounded_xl()
        .border_1()
        .border_color(palette.primary_scale.s300)
        .bg(palette.surface)
        .p_4()
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                this.open_context_menu(
                    ev.position,
                    build_chat_message_menu_items(&live_raw_md, None, false, false),
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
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
                    Button::new("global-live-turn-stop")
                        .danger()
                        .outline()
                        .small()
                        .loading(stopping)
                        .disabled(stopping)
                        .label("중지")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.stop_global_chat_turn(cx);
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
                    .w_full()
                    .min_w_0()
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
                .child("답변을 작성하고 있어요…"),
        );
    } else {
        let clarify_parsed = parse_clarify_blocks_with_streaming(&live.text, true);
        let parsed = parse_project_draft_blocks(&clarify_parsed.display_markdown);
        let has_display_md = !parsed.display_markdown.is_empty();
        if has_display_md {
            card = card.child(
                div()
                    .min_w_0()
                    .text_sm()
                    .text_color(palette.text_main)
                    .child(TextView::markdown("gchat-live-md", parsed.display_markdown).selectable(true)),
            );
        }
        if clarify_parsed.has_pending_block || !clarify_parsed.blocks.is_empty() {
            card = card.child(render_clarify_pending_card(theme));
        } else if !has_display_md {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("답변을 작성하고 있어요…"),
            );
        }
    }

    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .justify_start()
        .child(card)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tp_core::{ChatBusyProgress, GlobalChatMessage};

    fn sample_state_with_busy_thread(conv_id: &str) -> GlobalChatViewState {
        let mut state = GlobalChatViewState::default();
        let chat = GlobalChatConversation {
            id: conv_id.to_string(),
            title: "새 프로젝트".to_string(),
            running: true,
            created_at: "2026-12-21T00:00:00Z".to_string(),
            updated_at: "2026-12-21T00:00:00Z".to_string(),
            ..GlobalChatConversation::default()
        };
        state.selected_id = Some(conv_id.to_string());
        state.conversations = vec![chat.clone()];
        state.thread = Some(GlobalChatMessagesResponse {
            chat,
            messages: vec![GlobalChatMessage {
                id: 1,
                conversation_id: conv_id.to_string(),
                role: "user".to_string(),
                text: Some("hi".to_string()),
                ts: "2026-12-21T00:00:00Z".to_string(),
                ..GlobalChatMessage::default()
            }],
            draft: None,
            busy: Some(ChatBusyProgress {
                turn: Some(2),
                ..ChatBusyProgress::default()
            }),
        });
        state.live_turn = Some(ChatLiveTurn::default());
        state.stopping = true;
        state
    }

    #[test]
    fn apply_stream_done_invalidates_inflight_thread_req_and_clears_busy() {
        let mut state = sample_state_with_busy_thread("gc-1");
        let inflight_thread_token = state.thread_req.begin();
        let stream_token = state.stream_slot.begin();
        let draft = ProjectDraft {
            name: Some("Demo".to_string()),
            ..ProjectDraft::default()
        };
        let done = GlobalChatStreamDone {
            conversation_id: "gc-1".to_string(),
            turn: Some(2),
            status: "completed".to_string(),
            failed: false,
            message: Some(GlobalChatMessage {
                id: 2,
                conversation_id: "gc-1".to_string(),
                role: "assistant".to_string(),
                text: Some("done!".to_string()),
                ts: "2026-12-21T00:00:01Z".to_string(),
                finished_at: Some("2026-12-21T00:00:01Z".to_string()),
                ..GlobalChatMessage::default()
            }),
            has_draft: true,
            draft: Some(draft.clone()),
        };

        assert!(state.apply_stream_done(stream_token, "gc-1", &done));
        // A late pre-done snapshot carrying busy: Some(...) must be discarded.
        assert!(state.thread_req.finish(inflight_thread_token).is_none());
        assert!(!state.stream_slot.is_in_flight());
        assert!(state.live_turn.is_none());
        assert!(!state.stopping);
        assert!(!state.is_busy());
        assert!(!state.conversations[0].running);
        assert_eq!(state.conversations[0].draft, Some(draft.clone()));
        assert_eq!(state.active_draft(), Some(draft));
        assert_eq!(state.active_thread().unwrap().messages.len(), 2);
    }

    #[test]
    fn apply_stream_done_ignores_stale_stream_token() {
        let mut state = sample_state_with_busy_thread("gc-1");
        let inflight_thread_token = state.thread_req.begin();
        let stale_stream_token = state.stream_slot.begin();
        let _current_stream_token = state.stream_slot.begin();
        let done = GlobalChatStreamDone {
            conversation_id: "gc-1".to_string(),
            status: "completed".to_string(),
            ..GlobalChatStreamDone::default()
        };

        assert!(!state.apply_stream_done(stale_stream_token, "gc-1", &done));
        assert!(state.is_busy());
        assert!(state.live_turn.is_some());
        assert!(state.stopping);
        assert!(state.thread_req.finish(inflight_thread_token).is_some());
    }

    #[test]
    fn reset_for_profile_switch_clears_global_clarify_ui_state() {
        let mut state = GlobalChatViewState::default();
        state.clarify_ui.toggle_expanded_inactive("global:gc-1:2:0");
        assert!(state.clarify_ui.is_expanded_inactive("global:gc-1:2:0"));
        state.reset_for_profile_switch();
        assert!(!state.clarify_ui.is_expanded_inactive("global:gc-1:2:0"));
    }

    #[test]
    fn global_is_active_clarify_card_key_rejects_stale_cross_conv_and_busy() {
        let mut state = sample_state_with_busy_thread("gc-1");
        // Clear busy & live turn and add final assistant message
        state.live_turn = None;
        state.stopping = false;
        let thread = state.thread.as_mut().unwrap();
        thread.busy = None;
        thread.messages.push(GlobalChatMessage {
            id: 2,
            conversation_id: "gc-1".to_string(),
            role: "assistant".to_string(),
            text: Some("question".to_string()),
            ..GlobalChatMessage::default()
        });

        assert!(state.is_active_clarify_card_key("global:gc-1:2:0"));
        assert!(!state.is_active_clarify_card_key("global:gc-1:1:0"));
        assert!(!state.is_active_clarify_card_key("global:gc-2:2:0"));

        state.pending_user_text = Some("sending".to_string());
        assert!(!state.is_active_clarify_card_key("global:gc-1:2:0"));
        state.pending_user_text = None;

        state.thread.as_mut().unwrap().messages.push(GlobalChatMessage {
            id: 3,
            conversation_id: "gc-1".to_string(),
            role: "user".to_string(),
            text: Some("reply".to_string()),
            ..GlobalChatMessage::default()
        });
        assert!(!state.is_active_clarify_card_key("global:gc-1:2:0"));
    }
}
