use crate::chat_view::{
    ArtifactPreviewLoadingTarget, CachedArtifactSource, CachedAttachmentImage, CachedSvgPreview,
    ImageViewerEntry, ImageViewerModal, SvgInlineDisplay, build_draft_images,
    can_accept_external_paths_drop, image_format_from_mime_or_name, resolve_svg_inline_display,
};
use crate::clarify_card::{
    ClarifyTarget, ClarifyUiState, render_clarify_card, render_clarify_pending_card,
    resolve_global_clarify_mode,
};
use crate::context_menu::{
    CodeBlockMenuContext, ConversationMenuTarget, TextInputTarget,
    build_artifact_attachment_menu_items, build_chat_message_menu_items,
    build_conversation_item_menu_items, with_text_input_context_menu,
};
use crate::onboard_modal::render_onboard_panel;
use crate::shell::{
    ArtifactPreviewMode, DesktopShell, NavRoute, ProjectTab, SettingsCallback, ShellAsyncEvent,
    WebViewOpenOutcome, clipboard_has_image, extract_chat_clipboard_attachments,
    plan_in_app_artifact_preview, preview_content_kind_for_artifact,
    resolve_webview_open_outcome, validate_artifact_preview_size,
    write_artifact_browser_preview_file,
};
use crate::svg_preview::{SVG_PREVIEW_MAX_INPUT_BYTES, rasterize_svg_preview};
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{PillTone, format_relative_time, pill_badge, text_badge_size, text_secondary_size};
use crate::webview_preview::{PreviewArtifactRequest, is_webview_runtime_available};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{
    Disableable as _, Icon, IconName, InteractiveElementExt as _, Sizable as _, StyledExt as _,
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Entity, ExternalPaths, Image, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, ObjectFit, ParentElement as _, PathPromptOptions,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div,
    hsla, img, point,
    prelude::FluentBuilder as _, px, relative, rems,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::AbortHandle;
use tp_core::{
    CHAT_BUBBLE_MAX_WIDTH_RATIO, CHAT_FALLBACK_POLL_DELAY_MS, CHAT_RECONNECT_DELAY_MS,
    COMPOSER_MAX_FILE_BYTES, ChatAttachment, ChatLiveTurn, ChatScrollAction, ChatScrollTracker,
    ChatStreamConnection, ChatToolStatus, DraftAttachment, GLOBAL_CHAT_EXAMPLES,
    GLOBAL_CHAT_MAX_TEXT, GlobalChatConversation, GlobalChatMessage, GlobalChatMessagesResponse,
    GlobalChatStreamDone, GlobalChatStreamEvent, HTML_ARTIFACT_MAX_BYTES, HtmlArtifactKind,
    MarkdownSegment, ProjectDraft, RequestSlot, RequestToken, apply_done_to_global_thread,
    apply_global_stream_event_to_live_turn, archived_global_conversations, build_chat_send_files,
    canonical_draft_key, filter_archived_global_conversations, format_artifact_size,
    html_artifact_kind, infer_content_type, is_html_artifact_attachment, is_image_filename,
    main_global_conversation, parse_clarify_blocks, parse_clarify_blocks_with_streaming,
    parse_global_chat_file_params, parse_markdown_segments, parse_project_draft_blocks,
    resolve_global_draft, summarize_project_draft, upsert_global_conversation,
    validate_draft_attachments, validate_replace_draft_attachment,
};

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

    pub main_id: Option<String>,
    pub main_req: RequestSlot<()>,

    pub selected_id: Option<String>,
    pub thread: Option<GlobalChatMessagesResponse>,
    pub thread_req: RequestSlot<()>,
    pub thread_error: Option<String>,
    pub action_error: Option<String>,

    pub sending: bool,
    pub stopping: bool,
    pub resetting: bool,
    pub reset_notice: Option<String>,
    pub pending_user_text: Option<String>,
    pub pending_user_attachments: Vec<DraftAttachment>,
    pub pending_user_images: Vec<Option<Arc<Image>>>,

    pub live_turn: Option<ChatLiveTurn>,
    pub stream_slot: RequestSlot<()>,
    pub stream_abort: Option<AbortHandle>,
    pub poll_abort: Option<AbortHandle>,

    pub archive_modal_open: bool,
    pub archive_search_query: String,
    pub renaming_id: Option<String>,
    pub confirm_delete_id: Option<String>,
    pub expanded_draft_json: HashSet<String>,

    pub draft_attachments: Vec<DraftAttachment>,
    pub draft_images: Vec<Option<Arc<Image>>>,
    pub cached_images: HashMap<String, CachedAttachmentImage>,
    pub cached_artifacts: HashMap<String, CachedArtifactSource>,
    pub cached_svg_previews: HashMap<String, CachedSvgPreview>,
    pub expanded_artifact_code: HashSet<String>,
    pub artifact_preview: RequestSlot<(String, ArtifactPreviewLoadingTarget)>,
    pub image_viewer: Option<ImageViewerModal>,
    pub attachment_notice: Option<String>,

    pub draft_panel_open: bool,
    pub last_auto_opened_draft_key: String,
    pub pending_auto_open_draft: Option<ProjectDraft>,
    pub saved_project_banner: Option<(String, String)>,
    pub timeline_scroll: ScrollHandle,
    pub scroll_tracker: ChatScrollTracker,
    pub clarify_ui: ClarifyUiState,
}

impl Default for GlobalChatViewState {
    fn default() -> Self {
        Self {
            conversations: Vec::new(),
            conversations_loaded: false,
            list_req: RequestSlot::default(),
            list_error: None,
            main_id: None,
            main_req: RequestSlot::default(),
            selected_id: None,
            thread: None,
            thread_req: RequestSlot::default(),
            thread_error: None,
            action_error: None,
            sending: false,
            stopping: false,
            resetting: false,
            reset_notice: None,
            pending_user_text: None,
            pending_user_attachments: Vec::new(),
            pending_user_images: Vec::new(),
            live_turn: None,
            stream_slot: RequestSlot::default(),
            stream_abort: None,
            poll_abort: None,
            archive_modal_open: false,
            archive_search_query: String::new(),
            renaming_id: None,
            confirm_delete_id: None,
            expanded_draft_json: HashSet::new(),
            draft_attachments: Vec::new(),
            draft_images: Vec::new(),
            cached_images: HashMap::new(),
            cached_artifacts: HashMap::new(),
            cached_svg_previews: HashMap::new(),
            expanded_artifact_code: HashSet::new(),
            artifact_preview: RequestSlot::default(),
            image_viewer: None,
            attachment_notice: None,
            draft_panel_open: false,
            last_auto_opened_draft_key: String::new(),
            pending_auto_open_draft: None,
            saved_project_banner: None,
            timeline_scroll: ScrollHandle::new(),
            scroll_tracker: ChatScrollTracker::new(),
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
            if chat_copy.is_main {
                self.main_id = Some(chat_copy.id.clone());
            }
            self.conversations = upsert_global_conversation(&self.conversations, chat_copy);
        }
        self.clarify_ui.clear_custom_inputs();
        self.record_auto_open_draft_if_new();
        let msg_count = self.thread.as_ref().map_or(0, |t| t.messages.len());
        let (offset_y, max_offset_y) = self.timeline_scroll_metrics();
        let scroll_action = self
            .scroll_tracker
            .on_stream_done(msg_count, offset_y, max_offset_y);
        self.apply_timeline_scroll_action(scroll_action);
        true
    }

    pub fn is_viewing_archive(&self) -> bool {
        if let Some(thread) = self.active_thread() {
            return !thread.chat.is_main;
        }
        if let Some(sel) = self.selected_id.as_deref() {
            if let Some(main_id) = self.main_id.as_deref() {
                return sel != main_id;
            }
            if let Some(conv) = self.conversations.iter().find(|c| c.id == sel) {
                return !conv.is_main;
            }
        }
        false
    }

    pub fn archived_count(&self) -> usize {
        archived_global_conversations(&self.conversations).len()
    }

    pub fn can_reset(&self) -> bool {
        !self.is_viewing_archive()
            && !self.resetting
            && !self.sending
            && !self.is_busy()
            && self.live_turn.is_none()
            && !self.stopping
            && self.pending_user_text.is_none()
            && (self.selected_id.is_some() || self.main_id.is_some())
    }

    pub fn can_send(&self) -> bool {
        !self.is_viewing_archive()
            && !self.resetting
            && !self.sending
            && !self.is_busy()
            && self.live_turn.is_none()
            && !self.stopping
            && self.pending_user_text.is_none()
    }

    pub fn image_attach_disabled_reason(&self) -> Option<&'static str> {
        if self.is_viewing_archive() {
            return Some("이전 대화 아카이브는 읽기 전용이에요");
        }
        if self.resetting {
            return Some("새 주제로 전환하는 중에는 첨부할 수 없어요");
        }
        if self.sending
            || self.is_busy()
            || self.live_turn.is_some()
            || self.stopping
            || self.pending_user_text.is_some()
        {
            return Some("에이전트가 응답하는 중에는 첨부할 수 없어요");
        }
        None
    }

    pub fn can_accept_file_drop(&self) -> bool {
        self.can_send() && self.image_viewer.is_none() && !self.archive_modal_open
    }

    pub fn is_active_clarify_card_key(&self, card_key: &str) -> bool {
        if self.is_viewing_archive()
            || self.resetting
            || self.sending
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

    pub fn record_auto_open_draft_if_new(&mut self) -> bool {
        if self.is_viewing_archive() {
            return false;
        }
        let draft = self.active_draft();
        let draft_key = canonical_draft_key(draft.as_ref());
        if should_auto_open_draft_panel(
            false,
            draft.is_some(),
            &draft_key,
            &self.last_auto_opened_draft_key,
        ) {
            self.last_auto_opened_draft_key = draft_key;
            self.pending_auto_open_draft = draft;
            return true;
        }
        false
    }

    pub fn close_draft_panel_for_navigation(&mut self) {
        self.draft_panel_open = false;
        self.pending_auto_open_draft = None;
    }

    pub fn reset_draft_panel_tracking(&mut self) {
        self.draft_panel_open = false;
        self.pending_auto_open_draft = None;
        self.last_auto_opened_draft_key.clear();
    }

    pub fn begin_artifact_preview_request(
        &mut self,
        url: &str,
        target: ArtifactPreviewLoadingTarget,
    ) -> RequestToken {
        self.artifact_preview.begin_with((url.to_string(), target))
    }

    pub fn invalidate_artifact_preview_requests(&mut self) {
        self.artifact_preview.invalidate();
    }

    pub fn is_artifact_preview_request_current(
        &self,
        active_profile_id: Option<&str>,
        expected_profile_id: &str,
        expected_conversation_id: Option<&str>,
        req_token: RequestToken,
    ) -> bool {
        active_profile_id == Some(expected_profile_id)
            && self.selected_id.as_deref() == expected_conversation_id
            && self.artifact_preview.is_current(req_token)
    }

    pub fn finish_artifact_preview_request(&mut self, req_token: RequestToken) {
        let _ = self.artifact_preview.finish(req_token);
    }

    pub fn is_artifact_preview_loading(
        &self,
        url: &str,
        target: Option<ArtifactPreviewLoadingTarget>,
    ) -> bool {
        match (self.artifact_preview.in_flight(), target) {
            (Some((in_flight_url, in_flight_target)), Some(expected_target)) => {
                in_flight_url == url && *in_flight_target == expected_target
            }
            (Some((in_flight_url, _)), None) => in_flight_url == url,
            (None, _) => false,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.active_thread().is_some_and(|t| t.busy.is_some())
    }

    pub fn clear_pending_user_turn(&mut self) {
        self.pending_user_text = None;
        self.pending_user_attachments.clear();
        self.pending_user_images.clear();
    }

    pub fn clear_draft_attachments(&mut self) {
        self.draft_attachments.clear();
        self.draft_images.clear();
    }

    pub fn clear_transient_ui(&mut self) {
        self.archive_modal_open = false;
        self.image_viewer = None;
        self.attachment_notice = None;
        self.renaming_id = None;
        self.confirm_delete_id = None;
    }

    pub fn reset_for_profile_switch(&mut self) {
        self.abort_stream();
        self.abort_poll();
        self.list_req.invalidate();
        self.main_req.invalidate();
        self.thread_req.invalidate();
        self.conversations.clear();
        self.conversations_loaded = false;
        self.list_error = None;
        self.main_id = None;
        self.selected_id = None;
        self.thread = None;
        self.thread_error = None;
        self.action_error = None;
        self.sending = false;
        self.stopping = false;
        self.resetting = false;
        self.reset_notice = None;
        self.clear_pending_user_turn();
        self.live_turn = None;
        self.archive_modal_open = false;
        self.archive_search_query.clear();
        self.renaming_id = None;
        self.confirm_delete_id = None;
        self.expanded_draft_json.clear();
        self.clear_draft_attachments();
        self.cached_images.clear();
        self.cached_artifacts.clear();
        self.cached_svg_previews.clear();
        self.expanded_artifact_code.clear();
        self.invalidate_artifact_preview_requests();
        self.image_viewer = None;
        self.attachment_notice = None;
        self.reset_draft_panel_tracking();
        self.saved_project_banner = None;
        self.clarify_ui.reset();
        let action = self.scroll_tracker.reset();
        self.apply_timeline_scroll_action(action);
    }

    pub fn timeline_scroll_metrics(&self) -> (f32, f32) {
        let offset_y: f32 = self.timeline_scroll.offset().y.into();
        let max_offset_y: f32 = self.timeline_scroll.max_offset().y.into();
        (offset_y, max_offset_y)
    }

    pub fn apply_timeline_scroll_action(&mut self, action: ChatScrollAction) {
        match action {
            ChatScrollAction::KeepPosition => {}
            ChatScrollAction::ResetToTop => {
                self.timeline_scroll.set_offset(point(px(0.0), px(0.0)));
            }
            ChatScrollAction::ScrollToBottom => {
                self.timeline_scroll.scroll_to_bottom();
            }
            ChatScrollAction::PreserveOffset { offset_y } => {
                self.timeline_scroll
                    .set_offset(point(px(0.0), px(offset_y)));
            }
        }
    }

    pub fn leave_view(&mut self) {
        self.abort_stream();
        self.abort_poll();
        self.clear_transient_ui();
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
        if let Some(cid) = target_id {
            let changed = self.global_chat_state.selected_id.as_deref() != Some(cid.as_str());
            if changed {
                self.global_chat_state.abort_stream();
                self.global_chat_state.abort_poll();
                self.global_chat_state.selected_id = Some(cid.clone());
                self.global_chat_state.thread = None;
                self.global_chat_state.live_turn = None;
                self.global_chat_state.thread_error = None;
                self.global_chat_state.action_error = None;
                self.global_chat_state.reset_notice = None;
                self.global_chat_state.clear_pending_user_turn();
                self.global_chat_state.stopping = false;
                self.global_chat_state.renaming_id = None;
                self.global_chat_state.confirm_delete_id = None;
                self.global_chat_state.expanded_draft_json.clear();
                self.global_chat_state.expanded_artifact_code.clear();
                self.global_chat_state.invalidate_artifact_preview_requests();
                self.global_chat_state.clarify_ui.reset();
                self.global_chat_state.close_draft_panel_for_navigation();
                self.global_chat_state.saved_project_banner = None;
                let scroll_action = self
                    .global_chat_state
                    .scroll_tracker
                    .on_conversation_selected(&cid);
                self.global_chat_state
                    .apply_timeline_scroll_action(scroll_action);
            }
            self.load_global_chat_conversations(cx);
            if self.global_chat_state.main_id.is_none() {
                self.load_global_chat_main(false, cx);
            }
            self.load_global_chat_messages(cid, cx);
        } else {
            self.load_global_chat_conversations(cx);
            if let Some(cid) = self.global_chat_state.selected_id.clone() {
                if self.global_chat_state.main_id.is_none() {
                    self.load_global_chat_main(false, cx);
                }
                self.load_global_chat_messages(cid, cx);
            } else {
                self.load_global_chat_main(true, cx);
            }
        }
    }

    pub(crate) fn refresh_global_chat_on_topic_update(&mut self, cx: &mut Context<Self>) {
        self.load_global_chat_conversations(cx);
        if !self.global_chat_state.sending
            && !self.global_chat_state.resetting
            && let Some(cid) = self.global_chat_state.selected_id.clone()
            && self.global_chat_state.stream_abort.is_none()
            && !self.global_chat_state.stream_slot.is_in_flight()
        {
            self.load_global_chat_messages(cid, cx);
        }
    }

    pub(crate) fn load_global_chat_main(&mut self, select_main: bool, _cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_token = self.global_chat_state.main_req.begin();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_global_chat_main().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    if this.global_chat_state.main_req.finish(req_token).is_none() {
                        return;
                    }
                    match res {
                        Ok(resp) => {
                            let main_id = resp.chat.id.clone();
                            this.global_chat_state.main_id = Some(main_id.clone());
                            if let Some(existing) = this
                                .global_chat_state
                                .conversations
                                .iter_mut()
                                .find(|c| c.id == main_id)
                            {
                                *existing = resp.chat;
                            } else {
                                this.global_chat_state.conversations = upsert_global_conversation(
                                    &this.global_chat_state.conversations,
                                    resp.chat,
                                );
                            }
                            if select_main || this.global_chat_state.selected_id.is_none() {
                                let changed = this.global_chat_state.selected_id.as_deref()
                                    != Some(main_id.as_str());
                                this.global_chat_state.selected_id = Some(main_id.clone());
                                if changed {
                                    this.global_chat_state.thread = None;
                                    this.global_chat_state.thread_error = None;
                                    let scroll_action = this
                                        .global_chat_state
                                        .scroll_tracker
                                        .on_conversation_selected(&main_id);
                                    this.global_chat_state
                                        .apply_timeline_scroll_action(scroll_action);
                                }
                                this.load_global_chat_messages(main_id, cx);
                            }
                        }
                        Err(e) => {
                            if select_main {
                                this.global_chat_state.thread_error = Some(e.to_string());
                            }
                        }
                    }
                    cx.notify();
                }),
            )));
        });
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
                            if let Some(main) = main_global_conversation(&resp.conversations) {
                                this.global_chat_state.main_id = Some(main.id.clone());
                            }
                            this.global_chat_state.conversations = resp.conversations;

                            let selected_now = this.global_chat_state.selected_id.clone();
                            if let Some(ref sel) = selected_now
                                && !this
                                    .global_chat_state
                                    .conversations
                                    .iter()
                                    .any(|c| &c.id == sel)
                            {
                                this.return_to_main_global_chat(cx);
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
        self.global_chat_state.archive_modal_open = false;
        let is_main_target =
            self.global_chat_state.main_id.as_deref() == Some(conversation_id.as_str());
        if self.global_chat_state.selected_id.as_deref() == Some(conversation_id.as_str()) {
            cx.notify();
            return;
        }
        self.global_chat_state.abort_stream();
        self.global_chat_state.abort_poll();
        self.global_chat_state.selected_id = Some(conversation_id.clone());
        self.global_chat_state.thread = None;
        self.global_chat_state.thread_error = None;
        self.global_chat_state.action_error = None;
        self.global_chat_state.reset_notice = None;
        self.global_chat_state.live_turn = None;
        self.global_chat_state.clear_pending_user_turn();
        self.global_chat_state.stopping = false;
        self.global_chat_state.renaming_id = None;
        self.global_chat_state.confirm_delete_id = None;
        self.global_chat_state.image_viewer = None;
        self.global_chat_state.saved_project_banner = None;
        self.global_chat_state.expanded_draft_json.clear();
        self.global_chat_state.expanded_artifact_code.clear();
        self.global_chat_state.invalidate_artifact_preview_requests();
        self.global_chat_state.clarify_ui.reset();
        self.global_chat_state.close_draft_panel_for_navigation();
        let scroll_action = self
            .global_chat_state
            .scroll_tracker
            .on_conversation_selected(&conversation_id);
        self.global_chat_state
            .apply_timeline_scroll_action(scroll_action);
        self.route = NavRoute::GlobalChat {
            conversation_id: if is_main_target {
                None
            } else {
                Some(conversation_id.clone())
            },
        };
        self.load_global_chat_messages(conversation_id, cx);
        cx.notify();
    }

    pub(crate) fn return_to_main_global_chat(&mut self, cx: &mut Context<Self>) {
        self.global_chat_state.archive_modal_open = false;
        self.global_chat_state.renaming_id = None;
        self.global_chat_state.confirm_delete_id = None;
        let known_main = self.global_chat_state.main_id.clone().or_else(|| {
            main_global_conversation(&self.global_chat_state.conversations).map(|c| c.id.clone())
        });
        if let Some(main_id) = known_main {
            self.global_chat_state.main_id = Some(main_id.clone());
            self.select_global_chat_conversation(main_id, cx);
        } else {
            self.global_chat_state.abort_stream();
            self.global_chat_state.abort_poll();
            self.global_chat_state.selected_id = None;
            self.global_chat_state.thread = None;
            self.global_chat_state.thread_error = None;
            self.global_chat_state.live_turn = None;
            self.global_chat_state.clear_pending_user_turn();
            self.global_chat_state.image_viewer = None;
            self.global_chat_state.clarify_ui.reset();
            let scroll_action = self.global_chat_state.scroll_tracker.reset();
            self.global_chat_state
                .apply_timeline_scroll_action(scroll_action);
            self.route = NavRoute::GlobalChat {
                conversation_id: None,
            };
            self.load_global_chat_main(true, cx);
            cx.notify();
        }
    }

    pub(crate) fn open_global_chat_archive_modal(&mut self, cx: &mut Context<Self>) {
        self.global_chat_state.archive_modal_open = true;
        self.load_global_chat_conversations(cx);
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
                            let active_turn =
                                thread.busy.as_ref().and_then(|b| b.turn).or_else(|| {
                                    thread
                                        .messages
                                        .iter()
                                        .rev()
                                        .find(|m| m.role == "assistant" && m.text.is_none())
                                        .map(|m| m.id)
                                });
                            let chat_summary = thread.chat.clone();
                            if chat_summary.is_main {
                                this.global_chat_state.main_id = Some(chat_summary.id.clone());
                            }
                            this.global_chat_state.thread_error = None;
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
                            let msg_count = thread.messages.len();
                            this.global_chat_state.thread = Some(thread);
                            let (offset_y, max_offset_y) =
                                this.global_chat_state.timeline_scroll_metrics();
                            let scroll_action = this
                                .global_chat_state
                                .scroll_tracker
                                .on_thread_loaded(
                                    &conversation_id,
                                    msg_count,
                                    is_busy,
                                    offset_y,
                                    max_offset_y,
                                );
                            this.global_chat_state
                                .apply_timeline_scroll_action(scroll_action);
                            this.global_chat_state.record_auto_open_draft_if_new();
                            this.ensure_global_chat_attachment_images(cx);

                            if !is_busy {
                                this.global_chat_state.abort_stream();
                                this.global_chat_state.live_turn = None;
                                this.global_chat_state.stopping = false;
                                if matches!(this.route, NavRoute::GlobalChat { .. })
                                    && !this.global_chat_state.is_viewing_archive()
                                {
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
                                    && matches!(this.route, NavRoute::GlobalChat { .. })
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
                                        let delay =
                                            if conn == Some(ChatStreamConnection::Reconnecting) {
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

    pub(crate) fn reset_global_chat_session(&mut self, cx: &mut Context<Self>) {
        if !self.global_chat_state.can_reset() {
            return;
        }
        let Some(conv_id) = self
            .global_chat_state
            .selected_id
            .clone()
            .or_else(|| self.global_chat_state.main_id.clone())
        else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_chat_state.resetting = true;
        self.global_chat_state.action_error = None;
        self.global_chat_state.reset_notice = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.reset_global_chat(&conv_id, None).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    this.global_chat_state.resetting = false;
                    match res {
                        Ok(resp) => {
                            this.global_chat_state.conversations = upsert_global_conversation(
                                &this.global_chat_state.conversations,
                                resp.chat,
                            );
                            this.global_chat_state.expanded_draft_json.clear();
                            this.global_chat_state.clarify_ui.reset();
                            this.global_chat_state.reset_draft_panel_tracking();
                            if this
                                .onboard_modal
                                .as_ref()
                                .is_some_and(|m| m.origin_global_chat)
                                && let Some(mut modal) = this.onboard_modal.take()
                            {
                                modal.abort_clone_polling();
                            }
                            this.global_chat_state.saved_project_banner = None;
                            this.global_chat_state.reset_notice = Some(
                                "새 주제로 전환했어요. 이전 대화는 위쪽 타임라인에 그대로 남아 있어요."
                                    .to_string(),
                            );
                            if this.global_chat_state.selected_id.as_deref()
                                == Some(conv_id.as_str())
                            {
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

    pub(crate) fn submit_global_chat_composer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.global_chat_composer_input.read(cx).value().to_string();
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() && self.global_chat_state.draft_attachments.is_empty() {
            return;
        }
        self.send_global_chat_text_inner(trimmed, true, window, cx);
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
        include_composer_attachments: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.global_chat_state.can_send() {
            return;
        }
        let trimmed = text.trim().to_string();
        let files = if include_composer_attachments {
            match build_chat_send_files(&self.global_chat_state.draft_attachments) {
                Ok(f) => f,
                Err(e) => {
                    self.global_chat_state.action_error = Some(e);
                    cx.notify();
                    return;
                }
            }
        } else {
            Vec::new()
        };
        if trimmed.is_empty() && files.is_empty() {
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

        let pending_drafts = if include_composer_attachments {
            let drafts = std::mem::take(&mut self.global_chat_state.draft_attachments);
            let images = std::mem::take(&mut self.global_chat_state.draft_images);
            self.global_chat_composer_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            (drafts, images)
        } else {
            (Vec::new(), Vec::new())
        };

        let restore_drafts = pending_drafts.0.clone();
        let restore_images = pending_drafts.1.clone();
        self.global_chat_state.sending = true;
        self.global_chat_state.pending_user_text = Some(trimmed.clone());
        self.global_chat_state.pending_user_attachments = pending_drafts.0;
        self.global_chat_state.pending_user_images = pending_drafts.1;
        self.global_chat_state.action_error = None;
        self.global_chat_state.reset_notice = None;
        let scroll_action = self.global_chat_state.scroll_tracker.on_message_sent();
        self.global_chat_state
            .apply_timeline_scroll_action(scroll_action);

        let existing_id = self
            .global_chat_state
            .main_id
            .clone()
            .or_else(|| self.global_chat_state.selected_id.clone());
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let conv_id = match existing_id {
                Some(id) if !id.is_empty() => id,
                _ => match client.fetch_global_chat_main().await {
                    Ok(resp) => resp.chat.id,
                    Err(e) => {
                        let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                            Box::new(move |this, cx| {
                                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                                    return;
                                }
                                this.global_chat_state.sending = false;
                                this.global_chat_state.clear_pending_user_turn();
                                if include_composer_attachments
                                    && this.global_chat_state.draft_attachments.is_empty()
                                    && !restore_drafts.is_empty()
                                {
                                    this.global_chat_state.draft_attachments = restore_drafts;
                                    this.global_chat_state.draft_images = restore_images;
                                }
                                this.global_chat_state.action_error = Some(e.to_string());
                                cx.notify();
                            }),
                        )));
                        return;
                    }
                },
            };

            let send_res = client
                .send_global_chat_message_with_files(&conv_id, &trimmed, &files)
                .await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    this.global_chat_state.sending = false;
                    this.global_chat_state.clear_pending_user_turn();
                    match send_res {
                        Ok(resp) => {
                            let on_global_chat =
                                matches!(this.route, NavRoute::GlobalChat { .. });
                            let still_targeted = match this.global_chat_state.selected_id.as_deref()
                            {
                                None => true,
                                Some(sel) => sel == conv_id.as_str(),
                            };
                            this.global_chat_state.main_id = Some(conv_id.clone());
                            this.load_global_chat_conversations(cx);
                            if on_global_chat && still_targeted {
                                this.global_chat_state.selected_id = Some(conv_id.clone());
                                this.route = NavRoute::GlobalChat {
                                    conversation_id: None,
                                };
                                this.load_global_chat_messages(conv_id.clone(), cx);
                                this.start_global_chat_stream(conv_id, Some(resp.turn), 0, cx);
                            }
                        }
                        Err(e) => {
                            if include_composer_attachments
                                && this.global_chat_state.draft_attachments.is_empty()
                                && !restore_drafts.is_empty()
                            {
                                this.global_chat_state.draft_attachments = restore_drafts;
                                this.global_chat_state.draft_images = restore_images;
                            }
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
        self.global_chat_rename_input.update(cx, |s, cx| {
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
                                this.return_to_main_global_chat(cx);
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

    // -------------------------------------------------------- Attachments (pick / drop / paste / view / dl)

    pub(crate) fn pick_global_chat_attachments(&mut self, cx: &mut Context<Self>) {
        if !self.global_chat_state.can_send() {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("첨부할 파일 선택".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let _ = this.update(cx, |shell, cx| {
                shell.add_global_chat_draft_paths(paths, cx);
            });
        })
        .detach();
    }

    pub(crate) fn can_handle_global_chat_clipboard_paste(&self) -> bool {
        matches!(self.route, NavRoute::GlobalChat { .. })
            && !self.has_blocking_shell_overlay()
            && self.global_chat_state.can_accept_file_drop()
    }

    pub(crate) fn handle_global_chat_dropped_paths(
        &mut self,
        paths: &ExternalPaths,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_handle_global_chat_clipboard_paste() {
            return false;
        }
        let files: Vec<PathBuf> = paths.paths().to_vec();
        if files.is_empty() {
            return false;
        }
        self.add_global_chat_draft_paths(files, cx);
        true
    }

    pub(crate) fn handle_global_chat_clipboard_image_paste(
        &mut self,
        item: &ClipboardItem,
        cx: &mut Context<Self>,
    ) -> bool {
        if !clipboard_has_image(item) {
            return false;
        }
        if self.can_handle_global_chat_clipboard_paste() {
            let (drafts, paths) = extract_chat_clipboard_attachments(item);
            if !drafts.is_empty() {
                self.append_global_chat_drafts(drafts, cx);
            }
            if !paths.is_empty() {
                self.add_global_chat_draft_paths(paths, cx);
            }
        }
        true
    }

    fn add_global_chat_draft_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut drafts = Vec::new();
        for path in paths {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_string();
            match std::fs::read(&path) {
                Ok(bytes) => {
                    let content_type = infer_content_type(&name).to_string();
                    let is_image = is_image_filename(&name);
                    drafts.push(DraftAttachment {
                        name,
                        content_type,
                        bytes,
                        is_image,
                    });
                }
                Err(err) => {
                    self.global_chat_state.action_error = Some(format!("{name} 읽기 실패: {err}"));
                    cx.notify();
                    return;
                }
            }
        }
        self.append_global_chat_drafts(drafts, cx);
    }

    fn append_global_chat_drafts(
        &mut self,
        drafts: Vec<DraftAttachment>,
        cx: &mut Context<Self>,
    ) {
        let current_sizes: Vec<u64> = self
            .global_chat_state
            .draft_attachments
            .iter()
            .map(|d| d.bytes.len() as u64)
            .collect();
        let incoming: Vec<(&str, u64)> = drafts
            .iter()
            .map(|d| (d.name.as_str(), d.bytes.len() as u64))
            .collect();
        if let Err(err) = validate_draft_attachments(&current_sizes, &incoming) {
            self.global_chat_state.action_error = Some(err);
            cx.notify();
            return;
        }
        self.global_chat_state.action_error = None;
        let new_images = build_draft_images(&drafts);
        self.global_chat_state.draft_attachments.extend(drafts);
        self.global_chat_state.draft_images.extend(new_images);
        cx.notify();
    }

    pub(crate) fn append_global_chat_draft_attachment_checked(
        &mut self,
        draft: DraftAttachment,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let current_sizes: Vec<u64> = self
            .global_chat_state
            .draft_attachments
            .iter()
            .map(|d| d.bytes.len() as u64)
            .collect();
        validate_draft_attachments(&current_sizes, &[(draft.name.as_str(), draft.bytes.len() as u64)])?;
        self.global_chat_state.action_error = None;
        let new_images = build_draft_images(std::slice::from_ref(&draft));
        self.global_chat_state.draft_attachments.push(draft);
        self.global_chat_state.draft_images.extend(new_images);
        cx.notify();
        Ok(())
    }

    pub(crate) fn replace_global_chat_draft_attachment_checked(
        &mut self,
        draft_idx: usize,
        draft: DraftAttachment,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let current_sizes: Vec<u64> = self
            .global_chat_state
            .draft_attachments
            .iter()
            .map(|d| d.bytes.len() as u64)
            .collect();
        validate_replace_draft_attachment(
            &current_sizes,
            draft_idx,
            draft.name.as_str(),
            draft.bytes.len() as u64,
        )?;
        self.global_chat_state.action_error = None;
        let preview = build_draft_images(std::slice::from_ref(&draft))
            .into_iter()
            .next()
            .flatten();
        self.global_chat_state.draft_attachments[draft_idx] = draft;
        if draft_idx < self.global_chat_state.draft_images.len() {
            self.global_chat_state.draft_images[draft_idx] = preview;
        } else {
            self.global_chat_state.draft_images =
                build_draft_images(&self.global_chat_state.draft_attachments);
        }
        cx.notify();
        Ok(())
    }

    pub(crate) fn open_global_chat_draft_image_viewer(
        &mut self,
        target_draft_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = Vec::new();
        let mut draft_indices = Vec::new();
        let mut target_viewer_idx = 0usize;
        for (idx, draft) in self.global_chat_state.draft_attachments.iter().enumerate() {
            if !draft.is_image {
                continue;
            }
            let Some(image) = self
                .global_chat_state
                .draft_images
                .get(idx)
                .and_then(|o| o.clone())
            else {
                continue;
            };
            if idx == target_draft_idx {
                target_viewer_idx = items.len();
            }
            draft_indices.push(idx);
            items.push(ImageViewerEntry::new(
                format!("draft://global/{idx}"),
                draft.name.clone(),
                image,
                draft.bytes.clone(),
            ));
        }
        if !items.is_empty() {
            self.global_chat_state.image_viewer = Some(ImageViewerModal::new_draft_editor(
                items,
                target_viewer_idx,
                draft_indices,
            ));
            self.clear_image_viewer_text_input(window, cx);
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn remove_global_chat_draft_attachment(
        &mut self,
        idx: usize,
        cx: &mut Context<Self>,
    ) {
        if idx < self.global_chat_state.draft_attachments.len() {
            self.global_chat_state.draft_attachments.remove(idx);
        }
        if idx < self.global_chat_state.draft_images.len() {
            self.global_chat_state.draft_images.remove(idx);
        }
        cx.notify();
    }

    pub(crate) fn ensure_global_chat_attachment_images(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.global_chat_state.active_thread() else {
            return;
        };
        let mut to_fetch_images: Vec<(String, String, String)> = Vec::new();
        let mut to_fetch_svgs: Vec<(String, u64)> = Vec::new();
        for msg in &thread.messages {
            for att in &msg.attachments {
                if att.image
                    && !self.global_chat_state.cached_images.contains_key(&att.url)
                {
                    to_fetch_images.push((
                        att.url.clone(),
                        att.name.clone(),
                        att.content_type.clone(),
                    ));
                } else if !att.image
                    && html_artifact_kind(att) == Some(HtmlArtifactKind::Svg)
                    && !self
                        .global_chat_state
                        .cached_svg_previews
                        .contains_key(&att.url)
                {
                    to_fetch_svgs.push((att.url.clone(), att.size));
                }
            }
        }
        for (url, name, content_type) in to_fetch_images {
            self.fetch_global_chat_image_attachment(url, name, content_type, cx);
        }
        for (url, size) in to_fetch_svgs {
            self.fetch_global_chat_svg_preview(url, size, cx);
        }
    }

    pub(crate) fn fetch_global_chat_svg_preview(
        &mut self,
        url: String,
        advertised_size: u64,
        cx: &mut Context<Self>,
    ) {
        if advertised_size > SVG_PREVIEW_MAX_INPUT_BYTES as u64 {
            self.global_chat_state.cached_svg_previews.insert(
                url,
                CachedSvgPreview::Fallback(format!(
                    "SVG 파일이 인라인 미리보기 크기 제한({SVG_PREVIEW_MAX_INPUT_BYTES}B)을 초과했어요"
                )),
            );
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_chat_state
            .cached_svg_previews
            .insert(url.clone(), CachedSvgPreview::Loading);
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let outcome = match client
                .fetch_attachment_bytes(&url, SVG_PREVIEW_MAX_INPUT_BYTES)
                .await
            {
                Ok(bytes) => {
                    let source = Some(String::from_utf8_lossy(&bytes).into_owned());
                    let result = tokio::task::spawn_blocking(move || rasterize_svg_preview(&bytes))
                        .await
                        .unwrap_or_else(|err| Err(format!("SVG 렌더 작업 실패: {err}")));
                    (source, result)
                }
                Err(err) => (None, Err(err.to_string())),
            };
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let (source, result) = outcome;
                    if result.is_ok()
                        && let Some(src) = source
                        && !matches!(
                            this.global_chat_state.cached_artifacts.get(&url),
                            Some(CachedArtifactSource::Ready(_))
                        )
                    {
                        this.global_chat_state
                            .cached_artifacts
                            .insert(url.clone(), CachedArtifactSource::Ready(src));
                    }
                    match result {
                        Ok(rasterized) => {
                            let image = Arc::new(Image::from_bytes(
                                gpui_kit::ImageFormat::Png,
                                rasterized.png_bytes,
                            ));
                            this.global_chat_state.cached_svg_previews.insert(
                                url,
                                CachedSvgPreview::Ready {
                                    image,
                                    width: rasterized.width,
                                    height: rasterized.height,
                                },
                            );
                        }
                        Err(err) => {
                            this.global_chat_state
                                .cached_svg_previews
                                .insert(url, CachedSvgPreview::Fallback(err));
                        }
                    }
                    let (offset_y, max_offset_y) = this.global_chat_state.timeline_scroll_metrics();
                    let scroll_action = this
                        .global_chat_state
                        .scroll_tracker
                        .on_content_resized(offset_y, max_offset_y);
                    this.global_chat_state
                        .apply_timeline_scroll_action(scroll_action);
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn toggle_global_chat_artifact_code(
        &mut self,
        url: String,
        cx: &mut Context<Self>,
    ) {
        if self.global_chat_state.expanded_artifact_code.remove(&url) {
            cx.notify();
            return;
        }
        self.global_chat_state
            .expanded_artifact_code
            .insert(url.clone());
        if !matches!(
            self.global_chat_state.cached_artifacts.get(&url),
            Some(CachedArtifactSource::Ready(_) | CachedArtifactSource::Loading)
        ) {
            let Ok((profile_id, client)) = self.active_client() else {
                cx.notify();
                return;
            };
            self.global_chat_state
                .cached_artifacts
                .insert(url.clone(), CachedArtifactSource::Loading);
            let tx = self.event_tx.clone();
            self.runtime.spawn(async move {
                let result = client
                    .fetch_attachment_bytes(&url, HTML_ARTIFACT_MAX_BYTES as usize)
                    .await
                    .map_err(|e| e.to_string())
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
                let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                    Box::new(move |this, cx| {
                        if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                            return;
                        }
                        match result {
                            Ok(src) => {
                                this.global_chat_state
                                    .cached_artifacts
                                    .insert(url, CachedArtifactSource::Ready(src));
                            }
                            Err(err) => {
                                this.global_chat_state
                                    .cached_artifacts
                                    .insert(url, CachedArtifactSource::Error(err));
                            }
                        }
                        cx.notify();
                    }),
                )));
            });
        }
        cx.notify();
    }

    pub(crate) fn open_global_chat_artifact_full_view(
        &mut self,
        url: String,
        name: String,
        kind: HtmlArtifactKind,
        advertised_size: u64,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = validate_artifact_preview_size(advertised_size) {
            self.global_chat_state.action_error = Some(err);
            cx.notify();
            return;
        }
        match plan_in_app_artifact_preview(is_webview_runtime_available()) {
            Ok(plan) => {
                self.start_global_chat_artifact_preview(
                    url,
                    name,
                    kind,
                    advertised_size,
                    plan.mode,
                    ArtifactPreviewLoadingTarget::InAppWebView,
                    plan.fallback_notice,
                    cx,
                );
            }
            Err(err) => {
                self.global_chat_state.action_error = Some(err);
                cx.notify();
            }
        }
    }

    pub(crate) fn preview_global_chat_artifact_in_browser(
        &mut self,
        url: String,
        name: String,
        kind: HtmlArtifactKind,
        advertised_size: u64,
        cx: &mut Context<Self>,
    ) {
        self.start_global_chat_artifact_preview(
            url,
            name,
            kind,
            advertised_size,
            ArtifactPreviewMode::ExternalBrowser,
            ArtifactPreviewLoadingTarget::ExternalBrowser,
            None,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn start_global_chat_artifact_preview(
        &mut self,
        url: String,
        name: String,
        kind: HtmlArtifactKind,
        advertised_size: u64,
        mode: ArtifactPreviewMode,
        loading_target: ArtifactPreviewLoadingTarget,
        fallback_notice: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = validate_artifact_preview_size(advertised_size) {
            self.global_chat_state.action_error = Some(err);
            cx.notify();
            return;
        }
        let cached_src = match self.global_chat_state.cached_artifacts.get(&url) {
            Some(CachedArtifactSource::Ready(s)) => Some(s.clone()),
            _ => None,
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let conversation_id = self.global_chat_state.selected_id.clone();
        let req_seq = self
            .global_chat_state
            .begin_artifact_preview_request(&url, loading_target);
        self.webview_preview.cancel_pending_open();
        self.global_chat_state.action_error = None;

        if let Some(source) = cached_src {
            match mode {
                ArtifactPreviewMode::InAppWebView => {
                    self.open_loaded_global_artifact_in_webview(
                        profile_id,
                        conversation_id,
                        req_seq,
                        name,
                        kind,
                        source,
                        cx,
                    );
                }
                ArtifactPreviewMode::ExternalBrowser => {
                    self.spawn_global_artifact_browser_preview_file(
                        profile_id,
                        conversation_id,
                        req_seq,
                        name,
                        kind,
                        source,
                        fallback_notice,
                    );
                }
            }
            cx.notify();
            return;
        }

        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_attachment_bytes(&url, HTML_ARTIFACT_MAX_BYTES as usize)
                .await
                .map_err(|e| e.to_string())
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if !this.global_chat_state.is_artifact_preview_request_current(
                        this.active_profile_id.as_deref(),
                        &profile_id,
                        conversation_id.as_deref(),
                        req_seq,
                    ) {
                        return;
                    }
                    match result {
                        Ok(source) => {
                            if !matches!(
                                this.global_chat_state.cached_artifacts.get(&url),
                                Some(CachedArtifactSource::Ready(_))
                            ) {
                                this.global_chat_state
                                    .cached_artifacts
                                    .insert(url, CachedArtifactSource::Ready(source.clone()));
                            }
                            match mode {
                                ArtifactPreviewMode::InAppWebView => {
                                    this.open_loaded_global_artifact_in_webview(
                                        profile_id,
                                        conversation_id,
                                        req_seq,
                                        name,
                                        kind,
                                        source,
                                        cx,
                                    );
                                }
                                ArtifactPreviewMode::ExternalBrowser => {
                                    this.spawn_global_artifact_browser_preview_file(
                                        profile_id,
                                        conversation_id,
                                        req_seq,
                                        name,
                                        kind,
                                        source,
                                        fallback_notice,
                                    );
                                }
                            }
                        }
                        Err(err) => {
                            this.global_chat_state
                                .finish_artifact_preview_request(req_seq);
                            this.global_chat_state.action_error =
                                Some(format!("아티팩트 불러오기 실패: {err}"));
                            cx.notify();
                        }
                    }
                }),
            )));
        });
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn open_loaded_global_artifact_in_webview(
        &mut self,
        profile_id: String,
        conversation_id: Option<String>,
        req_seq: RequestToken,
        name: String,
        kind: HtmlArtifactKind,
        source: String,
        cx: &mut Context<Self>,
    ) {
        let request = PreviewArtifactRequest {
            filename: name.clone(),
            content: source.clone(),
            kind: preview_content_kind_for_artifact(kind),
        };
        let open_task = self.webview_preview.open_or_update(request, cx);
        cx.spawn(async move |this, cx| {
            let open_res = open_task.await;
            let _ = this.update(cx, |shell, cx| {
                if !shell.global_chat_state.is_artifact_preview_request_current(
                    shell.active_profile_id.as_deref(),
                    &profile_id,
                    conversation_id.as_deref(),
                    req_seq,
                ) {
                    return;
                }
                match resolve_webview_open_outcome(open_res) {
                    WebViewOpenOutcome::Opened => {
                        shell
                            .global_chat_state
                            .finish_artifact_preview_request(req_seq);
                        cx.notify();
                    }
                    WebViewOpenOutcome::FallbackToExternalBrowser { notice } => {
                        shell.spawn_global_artifact_browser_preview_file(
                            profile_id,
                            conversation_id,
                            req_seq,
                            name,
                            kind,
                            source,
                            Some(notice),
                        );
                    }
                    WebViewOpenOutcome::Failed(err) => {
                        shell
                            .global_chat_state
                            .finish_artifact_preview_request(req_seq);
                        shell.global_chat_state.action_error = Some(err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_global_artifact_browser_preview_file(
        &self,
        profile_id: String,
        conversation_id: Option<String>,
        req_seq: RequestToken,
        name: String,
        kind: HtmlArtifactKind,
        source: String,
        fallback_notice: Option<String>,
    ) {
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = write_artifact_browser_preview_file(&name, &source, kind);
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if !this.global_chat_state.is_artifact_preview_request_current(
                        this.active_profile_id.as_deref(),
                        &profile_id,
                        conversation_id.as_deref(),
                        req_seq,
                    ) {
                        return;
                    }
                    this.global_chat_state
                        .finish_artifact_preview_request(req_seq);
                    match result {
                        Ok(path) => {
                            if let Some(notice) = fallback_notice {
                                this.global_chat_state.attachment_notice = Some(notice);
                            }
                            cx.open_with_system(&path);
                        }
                        Err(err) => {
                            this.global_chat_state.action_error = Some(err);
                        }
                    }
                    cx.notify();
                }),
            )));
        });
    }

    pub(crate) fn open_global_chat_draft_panel(
        &mut self,
        draft: ProjectDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = canonical_draft_key(Some(&draft));
        if !key.is_empty() {
            self.global_chat_state.last_auto_opened_draft_key = key;
        }
        self.global_chat_state.pending_auto_open_draft = None;
        self.global_chat_state.draft_panel_open = true;
        self.open_onboard_modal_with_draft(draft, window, cx);
    }

    pub(crate) fn toggle_global_chat_draft_panel(
        &mut self,
        draft: ProjectDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.global_chat_state.draft_panel_open {
            self.global_chat_state.draft_panel_open = false;
            window.focus(&self.focus_handle, cx);
            cx.notify();
        } else if self
            .onboard_modal
            .as_ref()
            .is_some_and(|m| m.origin_global_chat)
        {
            self.global_chat_state.draft_panel_open = true;
            cx.notify();
        } else {
            self.open_global_chat_draft_panel(draft, window, cx);
        }
    }

    pub(crate) fn fetch_global_chat_image_attachment(
        &mut self,
        url: String,
        name: String,
        content_type: String,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_chat_state
            .cached_images
            .insert(url.clone(), CachedAttachmentImage::Loading);
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_attachment_bytes(&url, COMPOSER_MAX_FILE_BYTES as usize)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    match result {
                        Ok(bytes) => {
                            let fmt = image_format_from_mime_or_name(&content_type, &name);
                            let image = Arc::new(Image::from_bytes(fmt, bytes.clone()));
                            this.global_chat_state
                                .cached_images
                                .insert(url, CachedAttachmentImage::Ready { image, bytes });
                            let (offset_y, max_offset_y) =
                                this.global_chat_state.timeline_scroll_metrics();
                            let scroll_action = this
                                .global_chat_state
                                .scroll_tracker
                                .on_content_resized(offset_y, max_offset_y);
                            this.global_chat_state
                                .apply_timeline_scroll_action(scroll_action);
                        }
                        Err(err) => {
                            this.global_chat_state
                                .cached_images
                                .insert(url, CachedAttachmentImage::Error(err));
                        }
                    }
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn open_global_chat_image_viewer(
        &mut self,
        target_url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = Vec::new();
        let mut target_idx = 0usize;
        if let Some(thread) = self.global_chat_state.active_thread() {
            for msg in &thread.messages {
                for att in &msg.attachments {
                    if att.image
                        && let Some(CachedAttachmentImage::Ready { image, bytes }) =
                            self.global_chat_state.cached_images.get(&att.url)
                    {
                        if att.url == target_url {
                            target_idx = items.len();
                        }
                        items.push(ImageViewerEntry::new(
                            att.url.clone(),
                            att.name.clone(),
                            image.clone(),
                            bytes.clone(),
                        ));
                    }
                }
            }
        }
        if !items.is_empty() {
            self.global_chat_state.image_viewer = Some(ImageViewerModal::new(items, target_idx));
            self.clear_image_viewer_text_input(window, cx);
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn open_global_chat_attachment(
        &mut self,
        url: String,
        _cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let target_url = if let Some((cid, stored_name)) = parse_global_chat_file_params(&url)
            {
                match client.issue_global_chat_file_token(&cid, &stored_name).await {
                    Ok(tok) if !tok.url.trim().is_empty() => client.resolve_url(&tok.url),
                    _ => client.resolve_url(&url),
                }
            } else {
                client.resolve_url(&url)
            };
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    cx.open_url(&target_url);
                }),
            )));
        });
    }

    pub(crate) fn download_global_chat_attachment(
        &mut self,
        url: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        let runtime = self.runtime.clone();
        cx.spawn(async move |_, _| {
            let Ok(Ok(Some(dest_path))) = rx.await else {
                return;
            };
            runtime.spawn(async move {
                let res = client
                    .fetch_attachment_bytes(&url, COMPOSER_MAX_FILE_BYTES as usize)
                    .await;
                let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                    Box::new(move |this, cx| {
                        if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                            return;
                        }
                        match res {
                            Ok(bytes) => match std::fs::write(&dest_path, &bytes) {
                                Ok(()) => {
                                    this.global_chat_state.attachment_notice =
                                        Some(format!("저장됨: {}", dest_path.display()));
                                }
                                Err(err) => {
                                    this.global_chat_state.action_error =
                                        Some(format!("파일 저장 실패: {err}"));
                                }
                            },
                            Err(err) => {
                                this.global_chat_state.action_error =
                                    Some(format!("파일 다운로드 실패: {err}"));
                            }
                        }
                        cx.notify();
                    }),
                )));
            });
        })
        .detach();
    }

    // -------------------------------------------------------- SSE Stream & Polling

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
                            && matches!(this.route, NavRoute::GlobalChat { .. })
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
                                            this.ensure_global_chat_attachment_images(cx);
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
                                            let (offset_y, max_offset_y) =
                                                this.global_chat_state.timeline_scroll_metrics();
                                            let scroll_action = this
                                                .global_chat_state
                                                .scroll_tracker
                                                .on_stream_update(offset_y, max_offset_y);
                                            this.global_chat_state
                                                .apply_timeline_scroll_action(scroll_action);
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
                        && matches!(this.route, NavRoute::GlobalChat { .. })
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
                    if !matches!(this.route, NavRoute::GlobalChat { .. }) {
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

    pub(crate) fn handle_global_chat_timeline_layout_metrics(
        &mut self,
        expected_conversation_id: Option<&str>,
        offset_y: f32,
        max_offset_y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.route, NavRoute::GlobalChat { .. }) {
            return;
        }
        if self.global_chat_state.selected_id.as_deref() != expected_conversation_id {
            return;
        }
        let action = self
            .global_chat_state
            .scroll_tracker
            .on_layout_metrics(offset_y, max_offset_y);
        if matches!(
            action,
            ChatScrollAction::ScrollToBottom | ChatScrollAction::PreserveOffset { .. }
        ) {
            self.global_chat_state.apply_timeline_scroll_action(action);
            window.refresh();
            cx.notify();
        }
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

pub fn render_global_chat_view(
    shell: &DesktopShell,
    composer_input: &Entity<TextareaState>,
    rename_input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let state = &shell.global_chat_state;
    let active_thread = state.active_thread();
    let active_draft = state.active_draft();
    let active_draft_key = canonical_draft_key(active_draft.as_ref());
    let is_busy = state.is_busy();
    let is_archive = state.is_viewing_archive();
    let archived_count = state.archived_count();
    let can_reset = state.can_reset();
    let can_send = state.can_send();
    let can_accept_drop = state.can_accept_file_drop();
    let project_count = shell
        .chat_state
        .projects
        .iter()
        .filter(|p| !p.unsorted)
        .count();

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
    let active_conv_id = active_thread.map(|t| t.chat.id.clone());
    let is_renaming = active_conv_id
        .as_deref()
        .is_some_and(|cid| state.renaming_id.as_deref() == Some(cid));
    let is_confirming_delete = active_conv_id
        .as_deref()
        .is_some_and(|cid| state.confirm_delete_id.as_deref() == Some(cid));

    let archive_label = if archived_count > 0 {
        format!("아카이브 ({archived_count})")
    } else {
        "아카이브".to_string()
    };

    // Header
    let mut header = h_flex()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .justify_between()
        .items_center()
        .flex_wrap()
        .gap_2()
        .px_6()
        .py_3()
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .child(if is_renaming {
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(div().w(rems(20.0)).child(with_text_input_context_menu(
                    TextInputTarget::GlobalChatRename,
                    Input::new(rename_input),
                    cx,
                )))
                .child(
                    Button::new("global-chat-rename-save")
                        .primary()
                        .small()
                        .label("저장")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.commit_global_chat_rename(window, cx);
                        })),
                )
                .child(
                    Button::new("global-chat-rename-cancel")
                        .secondary()
                        .small()
                        .label("취소")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_global_chat_rename(cx);
                        })),
                )
                .into_any_element()
        } else {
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
                        .child(active_title.clone()),
                )
                .child(pill_badge(
                    format!("프로젝트 {project_count}개 읽기 전용"),
                    PillTone::Neutral,
                    &palette,
                    None,
                ))
                .child(if is_archive {
                    pill_badge("아카이브 · 읽기 전용", PillTone::Warning, &palette, None)
                } else {
                    pill_badge("메인 타임라인", PillTone::Primary, &palette, None)
                })
                .when_some(active_tool, |row, tool| {
                    row.child(pill_badge(tool.to_string(), PillTone::Info, &palette, None))
                })
                .into_any_element()
        });

    let mut header_actions = h_flex().flex_shrink_0().flex_wrap().gap_1p5().items_center();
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
    if is_archive {
        header_actions = header_actions.child(
            Button::new("global-chat-back-to-main-btn")
                .primary()
                .small()
                .label("메인으로 돌아가기")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.return_to_main_global_chat(cx);
                })),
        );
    } else {
        header_actions = header_actions.child(
            Button::new("global-chat-reset-btn")
                .secondary()
                .small()
                .loading(state.resetting)
                .disabled(!can_reset)
                .label("새 주제")
                .tooltip("현재 세션을 초기화하고 새 주제로 이어갑니다")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.reset_global_chat_session(cx);
                })),
        );
    }
    header_actions = header_actions.child(
        Button::new("global-chat-archive-btn")
            .secondary()
            .small()
            .label(archive_label)
            .tooltip("이전 전체 대화 아카이브 열람")
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_global_chat_archive_modal(cx);
            })),
    );
    if is_archive && !is_renaming && !is_confirming_delete {
        if let Some(cid_ren) = active_conv_id.clone() {
            let title_ren = active_title.clone();
            header_actions = header_actions.child(
                Button::new("global-chat-archive-rename-btn")
                    .ghost()
                    .small()
                    .icon(IconName::Settings2)
                    .label("이름 변경")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_global_chat_rename(cid_ren.clone(), title_ren.clone(), window, cx);
                    })),
            );
        }
        if let Some(cid_del) = active_conv_id.clone() {
            header_actions = header_actions.child(
                Button::new("global-chat-archive-delete-btn")
                    .ghost()
                    .small()
                    .icon(IconName::Delete)
                    .label("삭제")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.global_chat_state.confirm_delete_id = Some(cid_del.clone());
                        cx.notify();
                    })),
            );
        }
    }
    if !is_archive
        && state.pending_auto_open_draft.is_some()
        && state.image_viewer.is_none()
    {
        let shell_weak = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let _ = shell_weak.update(cx, |this, cx| {
                if !this.global_chat_state.is_viewing_archive()
                    && this.global_chat_state.image_viewer.is_none()
                    && let Some(draft) = this.global_chat_state.pending_auto_open_draft.take()
                {
                    this.open_global_chat_draft_panel(draft, window, cx);
                }
            });
        });
    }

    let show_draft_panel = !is_archive
        && active_draft.is_some()
        && state.draft_panel_open
        && shell
            .onboard_modal
            .as_ref()
            .is_some_and(|m| m.origin_global_chat);

    if let Some(draft) = active_draft.clone() {
        let draft_for_btn = draft;
        let btn = Button::new("global-chat-open-draft")
            .small()
            .icon(IconName::Plus)
            .label("프로젝트 초안")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_global_chat_draft_panel(draft_for_btn.clone(), window, cx);
            }));
        header_actions = header_actions.child(if show_draft_panel {
            btn.primary()
        } else {
            btn.secondary()
        });
    }
    header = header.child(header_actions);

    let drop_bg = palette.primary_scale.s50;
    let drop_border = palette.primary;

    let mut main_col = v_flex()
        .id("global-chat-drop-zone")
        .group("global-chat-drop-zone")
        .flex_1()
        .h_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(palette.background)
        .can_drop(move |dragged, _window, _cx| {
            dragged
                .downcast_ref::<ExternalPaths>()
                .is_some_and(|paths| can_accept_external_paths_drop(can_accept_drop, paths))
        })
        .drag_over::<ExternalPaths>(move |style, _paths, _window, _cx| {
            style.bg(drop_bg).border_2().border_color(drop_border)
        })
        .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
            this.handle_global_chat_dropped_paths(paths, cx);
        }))
        .child(header);

    // Banners
    if is_archive {
        main_col = main_col.child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .border_b_1()
                .border_color(palette.warning.s200)
                .bg(palette.warning.s50)
                .px_6()
                .py_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.warning.s800)
                        .child("이전 대화 아카이브를 읽기 전용으로 보고 있어요. 새 메시지는 메인 대화창에서 보낼 수 있어요."),
                )
                .child(
                    Button::new("global-chat-archive-banner-back")
                        .secondary()
                        .small()
                        .label("메인으로 돌아가기")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.return_to_main_global_chat(cx);
                        })),
                ),
        );
    }

    if let Some(notice) = state.reset_notice.clone() {
        main_col = main_col.child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .border_b_1()
                .border_color(palette.info.s200)
                .bg(palette.info.s50)
                .px_6()
                .py_2()
                .child(div().text_xs().text_color(palette.info.s800).child(notice))
                .child(
                    Button::new("global-chat-reset-notice-close")
                        .ghost()
                        .small()
                        .label("닫기")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.global_chat_state.reset_notice = None;
                            cx.notify();
                        })),
                ),
        );
    }

    if is_confirming_delete
        && let Some(cid_del_go) = active_conv_id.clone()
    {
        main_col = main_col.child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .border_b_1()
                .border_color(palette.danger.s200)
                .bg(palette.danger.s50)
                .px_6()
                .py_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.danger.s800)
                        .child("이 아카이브 대화를 삭제할까요? 메시지 기록이 함께 지워져요."),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .child(
                            Button::new("global-chat-delete-confirm")
                                .danger()
                                .small()
                                .label("대화 삭제")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_global_chat_conversation(cid_del_go.clone(), cx);
                                })),
                        )
                        .child(
                            Button::new("global-chat-delete-cancel")
                                .secondary()
                                .small()
                                .label("취소")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.global_chat_state.confirm_delete_id = None;
                                    cx.notify();
                                })),
                        ),
                ),
        );
    }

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
                .px_6()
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
                .justify_between()
                .items_center()
                .gap_2()
                .px_6()
                .py_2()
                .bg(palette.danger.s50)
                .border_b_1()
                .border_color(palette.danger.s200)
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(div().flex_1().min_w_0().child(err.to_string()))
                .when(state.action_error.is_some(), |row| {
                    row.child(
                        Button::new("global-chat-error-close")
                            .ghost()
                            .small()
                            .label("닫기")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.global_chat_state.action_error = None;
                                cx.notify();
                            })),
                    )
                }),
        );
    }

    // Timeline (full width matching chat_view.rs)
    let messages = active_thread.map(|t| t.messages.as_slice()).unwrap_or(&[]);
    let is_loading_thread = (state.selected_id.is_some()
        && active_thread.is_none()
        && state.thread_req.is_in_flight())
        || (state.selected_id.is_none() && state.main_req.is_in_flight());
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
        .gap_4()
        .p_6()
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
        timeline_inner = timeline_inner.child(render_empty_state(is_archive, &theme, cx));
    } else {
        let last_msg_id = messages.last().map(|m| m.id);
        let msg_count = messages.len();
        let is_busy_or_sending = state.sending
            || state.resetting
            || is_busy
            || state.live_turn.is_some()
            || state.pending_user_text.is_some()
            || state.stopping;
        let conv_scope = state.selected_id.as_deref().unwrap_or("none");
        for (msg_idx, msg) in messages.iter().enumerate() {
            if msg.role == "reset" {
                timeline_inner = timeline_inner.child(render_global_reset_divider(msg, &theme));
            } else if msg.role == "user" {
                timeline_inner = timeline_inner.child(render_user_bubble(
                    msg_idx,
                    msg.text.as_deref().unwrap_or(""),
                    &msg.attachments,
                    &[],
                    &[],
                    state,
                    &theme,
                    cx,
                ));
            } else if msg.text.is_none() && msg.attachments.is_empty() && !msg.failed {
                if let Some(live) = state.live_turn.as_ref() {
                    timeline_inner = timeline_inner.child(render_global_live_bubble(
                        live,
                        state.stopping,
                        &theme,
                        cx,
                    ));
                }
            } else {
                let is_last_message = msg_idx + 1 == msg_count && last_msg_id == Some(msg.id);
                timeline_inner = timeline_inner.child(render_assistant_bubble(
                    conv_scope,
                    msg_idx,
                    msg.id,
                    &msg.role,
                    msg.text.as_deref().unwrap_or(""),
                    &msg.attachments,
                    msg.agent.as_deref(),
                    msg.finished_at.as_deref().unwrap_or(&msg.ts),
                    msg.failed,
                    is_last_message,
                    is_archive,
                    is_busy_or_sending,
                    &active_draft_key,
                    state,
                    &theme,
                    cx,
                ));
            }
        }
        if let Some(pending_text) = state.pending_user_text.as_deref() {
            timeline_inner = timeline_inner.child(render_user_bubble(
                msg_count + 10_000,
                pending_text,
                &[],
                &state.pending_user_attachments,
                &state.pending_user_images,
                state,
                &theme,
                cx,
            ));
        }
        if is_busy
            && !messages
                .iter()
                .any(|m| m.role == "assistant" && m.text.is_none() && !m.failed)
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
        .overflow_y_scroll()
        .track_scroll(&state.timeline_scroll)
        .lock_scroll_axis()
        .child(timeline_inner);

    let scroll_handle_for_prepaint = state.timeline_scroll.clone();
    let expected_cid = state.selected_id.clone();
    let shell_weak = cx.entity().downgrade();
    let timeline = div()
        .relative()
        .w_full()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .on_children_prepainted(move |_, window, cx| {
            let offset_y: f32 = scroll_handle_for_prepaint.offset().y.into();
            let max_offset_y: f32 = scroll_handle_for_prepaint.max_offset().y.into();
            let shell_weak = shell_weak.clone();
            let expected_cid = expected_cid.clone();
            window.defer(cx, move |window, cx| {
                let _ = shell_weak.update(cx, |this, cx| {
                    this.handle_global_chat_timeline_layout_metrics(
                        expected_cid.as_deref(),
                        offset_y,
                        max_offset_y,
                        window,
                        cx,
                    );
                });
            });
        })
        .child(timeline_scroll_area)
        .vertical_scrollbar(&state.timeline_scroll);

    main_col = main_col.child(timeline);

    // Footer (archive banner vs composer with attachments)
    let footer: AnyElement = if is_archive {
        h_flex()
            .flex_shrink_0()
            .justify_between()
            .items_center()
            .gap_3()
            .border_t_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .px_6()
            .py_3()
            .child(
                div()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child("읽기 전용 아카이브 대화예요. 이어서 대화하려면 메인 대화창으로 이동하세요."),
            )
            .child(
                Button::new("global-chat-archive-footer-back")
                    .primary()
                    .small()
                    .label("메인으로 돌아가기")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.return_to_main_global_chat(cx);
                    })),
            )
            .into_any_element()
    } else {
        let draft_strip = (!state.draft_attachments.is_empty()).then(|| {
            let mut strip = h_flex().w_full().flex_wrap().items_center().gap_2();
            for (idx, draft) in state.draft_attachments.iter().enumerate() {
                let thumb = state.draft_images.get(idx).and_then(|o| o.clone());
                strip = strip.child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.background)
                        .px_2()
                        .py_1()
                        .when_some(thumb, |chip, image| {
                            chip.child(
                                div()
                                    .id(("global-chat-draft-thumb", idx))
                                    .cursor_pointer()
                                    .rounded_md()
                                    .overflow_hidden()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_global_chat_draft_image_viewer(idx, window, cx);
                                    }))
                                    .child(
                                        img(image)
                                            .w(px(36.0))
                                            .h(px(36.0))
                                            .rounded_md()
                                            .object_fit(ObjectFit::Cover),
                                    ),
                            )
                        })
                        .child(
                            v_flex()
                                .max_w(rems(11.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(palette.text_main)
                                        .truncate()
                                        .child(draft.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(rems(0.68))
                                        .text_color(palette.text_muted)
                                        .child(format_artifact_size(draft.bytes.len() as u64)),
                                ),
                        )
                        .child(
                            Button::new(("global-chat-draft-remove", idx))
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .disabled(state.sending)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_global_chat_draft_attachment(idx, cx);
                                })),
                        ),
                );
            }
            strip
        });

        let shell_weak_for_paste = cx.entity().downgrade();
        v_flex()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .gap_2()
            .border_t_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .when(can_accept_drop, |el| {
                el.group_drag_over::<ExternalPaths>("global-chat-drop-zone", move |style| {
                    style.bg(drop_bg)
                })
            })
            .px_6()
            .py_3p5()
            .when_some(state.attachment_notice.clone(), |col, notice| {
                col.child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.info.s200)
                        .bg(palette.info.s50)
                        .px_3()
                        .py_1p5()
                        .child(div().text_xs().text_color(palette.info.s800).child(notice))
                        .child(
                            Button::new("global-chat-notice-close")
                                .ghost()
                                .small()
                                .label("닫기")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.global_chat_state.attachment_notice = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(draft_strip, |col, strip| col.child(strip))
            .child(
                with_text_input_context_menu(
                    TextInputTarget::GlobalChatComposer,
                    Textarea::new(composer_input)
                        .w_full()
                        .min_w_0()
                        .max_h(px(140.))
                        .disabled(state.sending || is_busy || state.resetting)
                        .on_paste(move |item, _window, cx| {
                            if !clipboard_has_image(item) {
                                return false;
                            }
                            let _ = shell_weak_for_paste.update(cx, |this, cx| {
                                this.handle_global_chat_clipboard_image_paste(item, cx);
                            });
                            true
                        }),
                    cx,
                ),
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("global-chat-attach-file")
                            .secondary()
                            .icon(IconName::Plus)
                            .disabled(!can_send)
                            .label("파일 첨부")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pick_global_chat_attachments(cx);
                            })),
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
                            .disabled(!can_send)
                            .icon(IconName::ArrowUp)
                            .label("전송")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_global_chat_composer(window, cx);
                            }))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    };

    main_col = main_col.child(footer);

    if show_draft_panel
        && let Some(modal) = shell.onboard_modal.as_ref()
    {
        return h_flex()
            .flex_1()
            .w_full()
            .h_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(main_col)
            .child(render_onboard_panel(shell, modal, window, cx))
            .into_any_element();
    }

    main_col.into_any_element()
}

pub fn render_global_chat_archive_modal(
    state: &GlobalChatViewState,
    search_input: &Entity<InputState>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let archived = filter_archived_global_conversations(
        &state.conversations,
        &state.archive_search_query,
    );
    let total_archived = state.archived_count();

    let mut list = v_flex()
        .id("global-chat-archive-list-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .p_4()
        .gap_2();

    if !state.conversations_loaded && total_archived == 0 {
        list = list.child(
            div()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("이전 대화를 불러오는 중…"),
        );
    } else if total_archived == 0 {
        list = list.child(
            div()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("보관된 이전 대화가 없어요."),
        );
    } else if archived.is_empty() {
        list = list.child(
            div()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("일치하는 이전 대화가 없어요."),
        );
    } else {
        for (idx, conv) in archived.into_iter().enumerate() {
            let cid = conv.id.clone();
            let cid_ctx = conv.id.clone();
            let active = state.selected_id.as_deref() == Some(conv.id.as_str());
            let title = if conv.title.trim().is_empty() {
                "제목 없는 대화".to_string()
            } else {
                conv.title.clone()
            };
            let title_ctx = title.clone();
            let time_label = format_relative_time(&conv.updated_at);

            list = list.child(
                v_flex()
                    .id(("global-chat-archive-item", idx))
                    .cursor_pointer()
                    .gap_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(if active {
                        palette.primary_scale.s300
                    } else {
                        palette.border
                    })
                    .bg(if active {
                        palette.primary_scale.s50
                    } else {
                        palette.background
                    })
                    .hover(|s| if active { s } else { s.bg(palette.grey.s50) })
                    .px_3()
                    .py_2p5()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            this.open_context_menu(
                                ev.position,
                                build_conversation_item_menu_items(
                                    ConversationMenuTarget::GlobalChat,
                                    &cid_ctx,
                                    &title_ctx,
                                    false,
                                ),
                                window,
                                cx,
                            );
                            cx.stop_propagation();
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_global_chat_conversation(cid.clone(), cx);
                    }))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(palette.text_main)
                                    .child(title),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_1p5()
                                    .when(conv.draft.is_some(), |r| {
                                        r.child(pill_badge("초안", PillTone::Success, palette, None))
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(palette.text_muted)
                                            .child(time_label),
                                    ),
                            ),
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
                                    .text_xs()
                                    .text_color(palette.text_muted)
                                    .child(prev.to_string()),
                            )
                        },
                    ),
            );
        }
    }

    div()
        .id("global-chat-archive-modal-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0.0, 0.0, 0.0, 0.55))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.global_chat_state.archive_modal_open = false;
                cx.notify();
            }),
        )
        .child(
            v_flex()
                .id("global-chat-archive-modal-card")
                .w(rems(36.0))
                .h(rems(32.0))
                .max_w(relative(0.9))
                .max_h(relative(0.84))
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .px_5()
                        .py_3p5()
                        .border_b_1()
                        .border_color(palette.border)
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_base()
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child("전체 대화 아카이브"),
                                )
                                .child(pill_badge("읽기 전용", PillTone::Warning, palette, None)),
                        )
                        .child(
                            Button::new("global-chat-archive-modal-close")
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.global_chat_state.archive_modal_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1p5()
                        .px_4()
                        .py_2p5()
                        .border_b_1()
                        .border_color(palette.border)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(search_input).small()),
                        )
                        .when(!state.archive_search_query.is_empty(), |row| {
                            row.child(
                                Button::new("global-chat-archive-filter-clear")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Close)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.global_chat_state.archive_search_query.clear();
                                        this.global_chat_archive_search_input
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        cx.notify();
                                    })),
                            )
                        }),
                )
                .when_some(state.list_error.clone(), |col, err| {
                    col.child(
                        div()
                            .px_4()
                            .py_2()
                            .border_b_1()
                            .border_color(palette.danger.s200)
                            .bg(palette.danger.s50)
                            .text_xs()
                            .text_color(palette.danger.s700)
                            .child(err),
                    )
                })
                .child(list),
        )
        .into_any_element()
}

fn render_global_reset_divider(msg: &GlobalChatMessage, theme: &TpTheme) -> AnyElement {
    let palette = theme.palette;
    let body_text = msg.text.as_deref().unwrap_or("");
    let label = if body_text.trim().is_empty() {
        "새 주제로 전환했어요".to_string()
    } else {
        body_text.to_string()
    };
    let time_suffix = format_relative_time(&msg.ts);
    let full_label = if !time_suffix.is_empty() {
        format!("{label} · {time_suffix}")
    } else {
        label
    };
    h_flex()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .items_center()
        .gap_3()
        .py_2()
        .child(div().flex_1().h(px(1.0)).bg(palette.primary_scale.s200))
        .child(
            div()
                .px_2p5()
                .py_0p5()
                .rounded_full()
                .bg(palette.primary_scale.s50)
                .border_1()
                .border_color(palette.primary_scale.s200)
                .text_xs()
                .text_color(palette.primary)
                .child(full_label),
        )
        .child(div().flex_1().h(px(1.0)).bg(palette.primary_scale.s200))
        .into_any_element()
}

fn render_empty_state(is_archive: bool, theme: &TpTheme, cx: &mut Context<DesktopShell>) -> AnyElement {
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
                .child(if is_archive {
                    "아카이브 대화"
                } else {
                    "전체 대화"
                }),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .max_w(px(520.))
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child(if is_archive {
                    "이 아카이브에는 메시지가 없어요."
                } else {
                    "등록된 모든 프로젝트와 레포를 읽기 전용으로 조회하며 질문하거나, 새 프로젝트·새 GitHub 레포 초안을 만들어 바로 온보딩할 수 있어요."
                }),
        )
        .when(!is_archive, |col| {
            col.child(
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
                            .hover(|s| {
                                s.border_color(palette.primary_scale.s300)
                                    .bg(palette.primary_scale.s50)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.send_global_chat_text(prompt.clone(), window, cx);
                            }))
                            .child(ex)
                    })),
            )
        })
        .into_any_element()
}

#[derive(Debug, Default)]
struct ClassifiedGlobalAttachments<'a> {
    images: Vec<&'a ChatAttachment>,
    svg_inline: Vec<&'a ChatAttachment>,
    artifact_cards: Vec<&'a ChatAttachment>,
    other_files: Vec<&'a ChatAttachment>,
}

fn classify_global_message_attachments<'a>(
    attachments: &'a [ChatAttachment],
    cached_svg_previews: &HashMap<String, CachedSvgPreview>,
) -> ClassifiedGlobalAttachments<'a> {
    let mut out = ClassifiedGlobalAttachments::default();
    for att in attachments {
        if att.image {
            out.images.push(att);
        } else if is_html_artifact_attachment(att) {
            if html_artifact_kind(att) == Some(HtmlArtifactKind::Svg)
                && resolve_svg_inline_display(cached_svg_previews.get(&att.url))
                    != SvgInlineDisplay::FallbackCard
            {
                out.svg_inline.push(att);
            } else {
                out.artifact_cards.push(att);
            }
        } else {
            out.other_files.push(att);
        }
    }
    out
}

fn should_auto_open_draft_panel(
    is_archive: bool,
    has_draft: bool,
    draft_key: &str,
    last_auto_opened_key: &str,
) -> bool {
    !is_archive && has_draft && !draft_key.is_empty() && draft_key != last_auto_opened_key
}

fn render_global_html_artifact_card(
    id_key: usize,
    att: &ChatAttachment,
    kind: HtmlArtifactKind,
    state: &GlobalChatViewState,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let expanded = state.expanded_artifact_code.contains(&att.url);
    let cached = state.cached_artifacts.get(&att.url);
    let is_in_app_loading = state.is_artifact_preview_loading(
        &att.url,
        Some(ArtifactPreviewLoadingTarget::InAppWebView),
    );
    let is_browser_loading = state.is_artifact_preview_loading(
        &att.url,
        Some(ArtifactPreviewLoadingTarget::ExternalBrowser),
    );

    let url_toggle = att.url.clone();
    let url_dl = att.url.clone();
    let name_dl = att.name.clone();
    let url_browser = att.url.clone();
    let name_browser = att.name.clone();
    let url_preview = att.url.clone();
    let name_preview = att.name.clone();
    let att_size = att.size;
    let ctx_url = att.url.clone();
    let ctx_name = att.name.clone();
    let svg_ready = kind == HtmlArtifactKind::Svg
        && matches!(
            state.cached_svg_previews.get(&att.url),
            Some(CachedSvgPreview::Ready { .. })
        );

    v_flex()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden()
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                this.open_context_menu(
                    ev.position,
                    build_artifact_attachment_menu_items(
                        &ctx_url, &ctx_name, kind, att_size, svg_ready,
                    ),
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
                .border_b_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .px_3()
                .py_2()
                .child(
                    h_flex()
                        .min_w_0()
                        .flex_1()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .truncate()
                                .child(att.name.clone()),
                        )
                        .child(pill_badge(kind.badge(), PillTone::Info, &palette, None))
                        .child(
                            div()
                                .text_size(rems(0.7))
                                .text_color(palette.text_muted)
                                .child(format_artifact_size(att.size)),
                        ),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            Button::new(("gchat-artifact-code-toggle", id_key))
                                .secondary()
                                .label(if expanded { "코드 숨기기" } else { "코드 보기" })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_global_chat_artifact_code(url_toggle.clone(), cx);
                                })),
                        )
                        .child(
                            Button::new(("gchat-artifact-download", id_key))
                                .secondary()
                                .label("다운로드")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.download_global_chat_attachment(
                                        url_dl.clone(),
                                        name_dl.clone(),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new(("gchat-artifact-open-browser", id_key))
                                .secondary()
                                .icon(IconName::ExternalLink)
                                .loading(is_browser_loading)
                                .label(if is_browser_loading {
                                    "여는 중…"
                                } else {
                                    "브라우저에서 열기"
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.preview_global_chat_artifact_in_browser(
                                        url_browser.clone(),
                                        name_browser.clone(),
                                        kind,
                                        att_size,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new(("gchat-artifact-preview", id_key))
                                .primary()
                                .loading(is_in_app_loading)
                                .label(if is_in_app_loading {
                                    "여는 중…"
                                } else {
                                    "미리보기"
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_global_chat_artifact_full_view(
                                        url_preview.clone(),
                                        name_preview.clone(),
                                        kind,
                                        att_size,
                                        cx,
                                    );
                                })),
                        ),
                ),
        )
        .when(expanded, |col| {
            let body: AnyElement = match cached {
                Some(CachedArtifactSource::Ready(source)) => div()
                    .id(("gchat-artifact-code-body", id_key))
                    .max_h(rems(20.0))
                    .overflow_y_scrollbar()
                    .bg(palette.background)
                    .p_3()
                    .font_family(theme.typography.mono_family.clone())
                    .text_size(theme.typography.mono)
                    .text_color(palette.text_main)
                    .child(source.clone())
                    .into_any_element(),
                Some(CachedArtifactSource::Error(err)) => div()
                    .bg(palette.danger.s50)
                    .p_3()
                    .text_xs()
                    .text_color(palette.danger.s700)
                    .child(format!("소스 불러오기 실패: {err}"))
                    .into_any_element(),
                _ => div()
                    .p_3()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child("소스 불러오는 중…")
                    .into_any_element(),
            };
            col.child(body)
        })
        .into_any_element()
}

fn render_global_message_attachments(
    msg_idx: usize,
    attachments: &[ChatAttachment],
    state: &GlobalChatViewState,
    theme: &TpTheme,
    is_user_bubble: bool,
    cx: &mut Context<DesktopShell>,
) -> Option<AnyElement> {
    if attachments.is_empty() {
        return None;
    }
    let palette = &theme.palette;
    let classified = classify_global_message_attachments(attachments, &state.cached_svg_previews);
    let mut wrap = v_flex().gap_2().pt_1();

    if !classified.images.is_empty() {
        let mut img_row = h_flex().flex_wrap().items_start().gap_2();
        for (img_idx, att) in classified.images.iter().enumerate() {
            let att_url = att.url.clone();
            let att_name = att.name.clone();
            let id_key = msg_idx * 1000 + img_idx;
            let cached = state.cached_images.get(&att.url);
            let tile: AnyElement = match cached {
                Some(CachedAttachmentImage::Ready { image, .. }) => {
                    let open_url = att_url.clone();
                    v_flex()
                        .id(("global-chat-img-thumb", id_key))
                        .cursor_pointer()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .overflow_hidden()
                        .hover(|s| s.border_color(palette.primary))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_global_chat_image_viewer(&open_url, window, cx);
                        }))
                        .child(
                            img(image.clone())
                                .h(px(120.0))
                                .max_w(px(220.0))
                                .object_fit(ObjectFit::Contain),
                        )
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .max_w(px(220.0))
                                .text_size(rems(0.7))
                                .text_color(palette.text_muted)
                                .truncate()
                                .child(att_name),
                        )
                        .into_any_element()
                }
                Some(CachedAttachmentImage::Error(err)) => v_flex()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.danger.s200)
                    .bg(palette.danger.s50)
                    .p_2()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.danger.s700)
                            .child(format!("{att_name}: {err}")),
                    )
                    .child(
                        Button::new(("global-chat-img-retry", id_key))
                            .secondary()
                            .small()
                            .label("다시 불러오기")
                            .on_click(cx.listener({
                                let att_ct = att.content_type.clone();
                                move |this, _, _, cx| {
                                    this.fetch_global_chat_image_attachment(
                                        att_url.clone(),
                                        att_name.clone(),
                                        att_ct.clone(),
                                        cx,
                                    );
                                }
                            })),
                    )
                    .into_any_element(),
                _ => div()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .px_3()
                    .py_4()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child(format!("{att_name} 불러오는 중…"))
                    .into_any_element(),
            };
            img_row = img_row.child(tile);
        }
        wrap = wrap.child(img_row);
    }

    if !classified.svg_inline.is_empty() {
        let mut svg_row = h_flex().flex_wrap().items_start().gap_2();
        for (svg_idx, att) in classified.svg_inline.iter().enumerate() {
            let att_url = att.url.clone();
            let att_name = att.name.clone();
            let open_size = att.size;
            let cached = state.cached_svg_previews.get(&att.url);
            let id_key = msg_idx * 1000 + svg_idx;
            let tile: AnyElement = match cached {
                Some(CachedSvgPreview::Ready { image, .. }) => {
                    let open_url = att_url.clone();
                    let open_name = att_name.clone();
                    let ctx_url = att_url.clone();
                    let ctx_name = att_name.clone();
                    let is_preview_loading = state.is_artifact_preview_loading(&att.url, None);
                    v_flex()
                        .id(("global-chat-svg-thumb", id_key))
                        .cursor_pointer()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.background)
                        .overflow_hidden()
                        .hover(|s| s.border_color(palette.primary))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                this.open_context_menu(
                                    ev.position,
                                    build_artifact_attachment_menu_items(
                                        &ctx_url,
                                        &ctx_name,
                                        HtmlArtifactKind::Svg,
                                        open_size,
                                        true,
                                    ),
                                    window,
                                    cx,
                                );
                                cx.stop_propagation();
                            }),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_global_chat_artifact_full_view(
                                open_url.clone(),
                                open_name.clone(),
                                HtmlArtifactKind::Svg,
                                open_size,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(hsla(0.0, 0.0, 1.0, 1.0))
                                .p_2()
                                .child(
                                    img(image.clone())
                                        .h(px(140.0))
                                        .max_w(px(260.0))
                                        .object_fit(ObjectFit::Contain),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .gap_1p5()
                                .border_t_1()
                                .border_color(palette.border)
                                .px_2()
                                .py_1()
                                .max_w(px(276.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(rems(0.7))
                                        .text_color(palette.text_muted)
                                        .truncate()
                                        .child(att_name),
                                )
                                .child(pill_badge(
                                    if is_preview_loading {
                                        "여는 중…"
                                    } else {
                                        "SVG"
                                    },
                                    PillTone::Info,
                                    palette,
                                    None,
                                )),
                        )
                        .into_any_element()
                }
                _ => {
                    let ctx_url = att_url.clone();
                    let ctx_name = att_name.clone();
                    div()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.background)
                        .px_3()
                        .py_4()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                this.open_context_menu(
                                    ev.position,
                                    build_artifact_attachment_menu_items(
                                        &ctx_url,
                                        &ctx_name,
                                        HtmlArtifactKind::Svg,
                                        open_size,
                                        false,
                                    ),
                                    window,
                                    cx,
                                );
                                cx.stop_propagation();
                            }),
                        )
                        .child(format!("{att_name} 미리보기 불러오는 중…"))
                        .into_any_element()
                }
            };
            svg_row = svg_row.child(tile);
        }
        wrap = wrap.child(svg_row);
    }

    for (art_idx, att) in classified.artifact_cards.iter().enumerate() {
        if let Some(kind) = html_artifact_kind(att) {
            wrap = wrap.child(render_global_html_artifact_card(
                msg_idx * 1000 + art_idx,
                att,
                kind,
                state,
                theme,
                cx,
            ));
        }
    }

    if !classified.other_files.is_empty() {
        let mut file_row = h_flex().flex_wrap().gap_1p5();
        for (f_idx, att) in classified.other_files.iter().enumerate() {
            let open_url = att.url.clone();
            let dl_url = att.url.clone();
            let dl_name = att.name.clone();
            let chip_bg = if is_user_bubble {
                palette.surface
            } else {
                palette.background
            };
            file_row = file_row.child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(chip_bg)
                    .px_2p5()
                    .py_1()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(palette.text_main)
                            .child(format!(
                                "{} ({})",
                                att.name,
                                format_artifact_size(att.size)
                            )),
                    )
                    .child(
                        Button::new(("global-chat-file-open", msg_idx * 1000 + f_idx))
                            .ghost()
                            .small()
                            .label("열기")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_global_chat_attachment(open_url.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new(("global-chat-file-dl", msg_idx * 1000 + f_idx))
                            .ghost()
                            .small()
                            .label("다운로드")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.download_global_chat_attachment(
                                    dl_url.clone(),
                                    dl_name.clone(),
                                    cx,
                                );
                            })),
                    ),
            );
        }
        wrap = wrap.child(file_row);
    }

    Some(wrap.into_any_element())
}

#[allow(clippy::too_many_arguments)]
fn render_user_bubble(
    msg_idx: usize,
    text: &str,
    attachments: &[ChatAttachment],
    pending_drafts: &[DraftAttachment],
    pending_images: &[Option<Arc<Image>>],
    state: &GlobalChatViewState,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let raw_md = text.to_string();
    let has_text = !text.trim().is_empty();
    let has_artifact_card = !classify_global_message_attachments(
        attachments,
        &state.cached_svg_previews,
    )
    .artifact_cards
    .is_empty();
    let att_el = render_global_message_attachments(msg_idx, attachments, state, theme, true, cx);

    let pending_el = (!pending_drafts.is_empty()).then(|| {
        let mut row = h_flex().flex_wrap().gap_2().pt_1();
        for (idx, draft) in pending_drafts.iter().enumerate() {
            let thumb = pending_images.get(idx).and_then(|o| o.clone());
            row = row.child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .px_2()
                    .py_1()
                    .when_some(thumb, |chip, image| {
                        chip.child(
                            img(image)
                                .w(px(36.0))
                                .h(px(36.0))
                                .rounded_md()
                                .object_fit(ObjectFit::Cover),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(palette.text_main)
                            .child(format!(
                                "{} ({})",
                                draft.name,
                                format_artifact_size(draft.bytes.len() as u64)
                            )),
                    ),
            );
        }
        row
    });

    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .justify_end()
        .child(
            v_flex()
                .min_w_0()
                .max_w(relative(CHAT_BUBBLE_MAX_WIDTH_RATIO))
                .when(has_artifact_card, |c| c.w_full())
                .gap_1p5()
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
                .when(has_text, |col| col.child(text.to_string()))
                .when_some(att_el, |col, el| col.child(el))
                .when_some(pending_el, |col, el| col.child(el)),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_assistant_bubble(
    conv_scope: &str,
    msg_idx: usize,
    msg_id: i64,
    role: &str,
    text: &str,
    attachments: &[ChatAttachment],
    agent: Option<&str>,
    ts: &str,
    failed: bool,
    is_last_message: bool,
    is_archive: bool,
    is_busy_or_sending: bool,
    active_draft_key: &str,
    state: &GlobalChatViewState,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let expanded_draft_json = &state.expanded_draft_json;
    let clarify_ui = &state.clarify_ui;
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

    let has_artifact_card = !classify_global_message_attachments(
        attachments,
        &state.cached_svg_previews,
    )
    .artifact_cards
    .is_empty();
    let raw_md_card = text.to_string();
    let mut card = v_flex()
        .min_w_0()
        .max_w(relative(CHAT_BUBBLE_MAX_WIDTH_RATIO))
        .when(has_clarify || has_artifact_card, |c| c.w_full())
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
                            "초안 패널 열기"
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
                                if is_active_draft
                                    && this
                                        .onboard_modal
                                        .as_ref()
                                        .is_some_and(|m| m.origin_global_chat)
                                {
                                    this.global_chat_state.draft_panel_open = true;
                                    cx.notify();
                                } else {
                                    this.open_global_chat_draft_panel(draft.clone(), window, cx);
                                }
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

    if let Some(att_el) =
        render_global_message_attachments(msg_idx, attachments, state, theme, false, cx)
    {
        card = card.child(att_el);
    }

    if let Some(clarify_parsed) = clarify_parsed
        && !clarify_parsed.blocks.is_empty()
    {
        let clarify_mode =
            resolve_global_clarify_mode(is_last_message, failed, is_archive || is_busy_or_sending);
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
                    .child(
                        TextView::markdown("gchat-live-md", parsed.display_markdown)
                            .selectable(true),
                    ),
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
    use tp_core::ChatBusyProgress;

    fn sample_state_with_busy_thread(conv_id: &str) -> GlobalChatViewState {
        let mut state = GlobalChatViewState::default();
        let chat = GlobalChatConversation {
            id: conv_id.to_string(),
            title: "새 프로젝트".to_string(),
            running: true,
            is_main: true,
            created_at: "2026-12-21T00:00:00Z".to_string(),
            updated_at: "2026-12-21T00:00:00Z".to_string(),
            ..GlobalChatConversation::default()
        };
        state.main_id = Some(conv_id.to_string());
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
    fn reset_for_profile_switch_clears_global_clarify_archive_and_attachment_state() {
        let mut state = GlobalChatViewState::default();
        state.clarify_ui.toggle_expanded_inactive("global:gc-1:2:0");
        state.main_id = Some("gc-main".to_string());
        state.archive_modal_open = true;
        state.archive_search_query = "query".to_string();
        state.reset_notice = Some("reset".to_string());
        state.attachment_notice = Some("saved".to_string());
        state.draft_attachments.push(DraftAttachment {
            name: "a.txt".to_string(),
            content_type: "text/plain".to_string(),
            bytes: b"hi".to_vec(),
            is_image: false,
        });
        assert!(state.clarify_ui.is_expanded_inactive("global:gc-1:2:0"));

        state.reset_for_profile_switch();

        assert!(!state.clarify_ui.is_expanded_inactive("global:gc-1:2:0"));
        assert!(state.main_id.is_none());
        assert!(!state.archive_modal_open);
        assert!(state.archive_search_query.is_empty());
        assert!(state.reset_notice.is_none());
        assert!(state.attachment_notice.is_none());
        assert!(state.draft_attachments.is_empty());
        assert!(state.draft_images.is_empty());
        assert!(state.cached_images.is_empty());
        assert!(state.image_viewer.is_none());
    }

    #[test]
    fn archive_state_guards_send_reset_drop_and_clarify() {
        let main = GlobalChatConversation {
            id: "gc-main".to_string(),
            title: "메인".to_string(),
            is_main: true,
            ..GlobalChatConversation::default()
        };
        let arch = GlobalChatConversation {
            id: "gc-arch".to_string(),
            title: "이전".to_string(),
            is_main: false,
            ..GlobalChatConversation::default()
        };
        let mut state = GlobalChatViewState::default();
        state.conversations = vec![main.clone(), arch.clone()];
        state.main_id = Some("gc-main".to_string());
        state.selected_id = Some("gc-main".to_string());
        state.thread = Some(GlobalChatMessagesResponse {
            chat: main,
            messages: vec![GlobalChatMessage {
                id: 2,
                conversation_id: "gc-main".to_string(),
                role: "assistant".to_string(),
                text: Some("question".to_string()),
                ..GlobalChatMessage::default()
            }],
            draft: None,
            busy: None,
        });

        assert_eq!(state.archived_count(), 1);
        assert!(!state.is_viewing_archive());
        assert!(state.can_send());
        assert!(state.can_reset());
        assert!(state.can_accept_file_drop());
        assert!(state.is_active_clarify_card_key("global:gc-main:2:0"));

        // Opening archive modal disables file drop
        state.archive_modal_open = true;
        assert!(!state.can_accept_file_drop());
        state.archive_modal_open = false;

        // Switching to archived conversation makes view read-only
        state.selected_id = Some("gc-arch".to_string());
        state.thread = Some(GlobalChatMessagesResponse {
            chat: arch,
            messages: vec![GlobalChatMessage {
                id: 9,
                conversation_id: "gc-arch".to_string(),
                role: "assistant".to_string(),
                text: Some("old question".to_string()),
                ..GlobalChatMessage::default()
            }],
            draft: None,
            busy: None,
        });
        assert!(state.is_viewing_archive());
        assert!(!state.can_send());
        assert!(!state.can_reset());
        assert!(!state.can_accept_file_drop());
        assert!(!state.is_active_clarify_card_key("global:gc-arch:9:0"));
    }

    #[test]
    fn global_is_active_clarify_card_key_rejects_stale_cross_conv_and_busy() {
        let mut state = sample_state_with_busy_thread("gc-1");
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

        state.resetting = true;
        assert!(!state.is_active_clarify_card_key("global:gc-1:2:0"));
        state.resetting = false;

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

    #[test]
    fn scroll_tracker_keeps_position_when_scrolled_up_and_scrolls_only_when_expected() {
        let mut state = sample_state_with_busy_thread("gc-1");

        // Initial conversation select & thread load scrolls to bottom.
        assert_eq!(
            state.scroll_tracker.on_conversation_selected("gc-1"),
            ChatScrollAction::ResetToTop
        );
        assert_eq!(
            state
                .scroll_tracker
                .on_thread_loaded("gc-1", 1, true, 0.0, 0.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(state.scroll_tracker.take_pending_scroll_to_bottom());
        assert_eq!(
            state.scroll_tracker.on_layout_metrics(-1200.0, 1200.0),
            ChatScrollAction::KeepPosition
        );
        assert!(state.scroll_tracker.is_pinned_to_bottom());

        // User scrolls up to read earlier messages.
        assert_eq!(
            state.scroll_tracker.on_layout_metrics(-300.0, 1200.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!state.scroll_tracker.is_pinned_to_bottom());

        // Streaming update while scrolled up must keep position.
        assert_eq!(
            state.scroll_tracker.on_stream_update(-300.0, 1400.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!state.scroll_tracker.has_pending_scroll_to_bottom());

        // Image/content resize while scrolled up must keep position.
        assert_eq!(
            state.scroll_tracker.on_content_resized(-300.0, 1600.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!state.scroll_tracker.has_pending_scroll_to_bottom());

        // Stream done while scrolled up must keep position (note: headless ScrollHandle reports 0,0).
        // Simulate real unpinned state by checking tracker directly for stream_done + idle poll.
        assert_eq!(
            state.scroll_tracker.on_stream_done(2, -300.0, 1600.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!state.scroll_tracker.has_pending_scroll_to_bottom());

        // Idle 10s poll reload while scrolled up must keep position (both same and new message count).
        assert_eq!(
            state
                .scroll_tracker
                .on_thread_loaded("gc-1", 2, false, -300.0, 1600.0),
            ChatScrollAction::KeepPosition
        );
        assert_eq!(
            state
                .scroll_tracker
                .on_thread_loaded("gc-1", 3, false, -300.0, 1800.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!state.scroll_tracker.has_pending_scroll_to_bottom());

        // User sending a message forces scroll to bottom even when scrolled up.
        assert_eq!(
            state.scroll_tracker.on_message_sent(),
            ChatScrollAction::ScrollToBottom
        );
        assert!(state.scroll_tracker.is_pinned_to_bottom());
        assert!(state.scroll_tracker.take_pending_scroll_to_bottom());

        // Switching conversations resets to top and arms scroll-to-bottom on load.
        assert_eq!(
            state.scroll_tracker.on_conversation_selected("gc-2"),
            ChatScrollAction::ResetToTop
        );
        assert_eq!(
            state
                .scroll_tracker
                .on_thread_loaded("gc-2", 5, false, 0.0, 0.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(state.scroll_tracker.take_pending_scroll_to_bottom());

        // Profile switch resets scroll tracker cleanly.
        state.reset_for_profile_switch();
        assert!(state.scroll_tracker.is_pinned_to_bottom());
        assert!(!state.scroll_tracker.has_pending_scroll_to_bottom());
    }

    #[test]
    fn global_image_attach_disabled_reason_covers_archive_reset_and_busy() {
        let mut state = sample_state_with_busy_thread("gc-1");
        // Busy / live_turn / stopping
        assert_eq!(
            state.image_attach_disabled_reason(),
            Some("에이전트가 응답하는 중에는 첨부할 수 없어요")
        );

        state.live_turn = None;
        state.stopping = false;
        state.thread.as_mut().unwrap().busy = None;
        assert_eq!(state.image_attach_disabled_reason(), None);

        // Sending
        state.sending = true;
        assert_eq!(
            state.image_attach_disabled_reason(),
            Some("에이전트가 응답하는 중에는 첨부할 수 없어요")
        );
        state.sending = false;

        // Resetting
        state.resetting = true;
        assert_eq!(
            state.image_attach_disabled_reason(),
            Some("새 주제로 전환하는 중에는 첨부할 수 없어요")
        );
        state.resetting = false;

        // Archive read-only
        state.thread.as_mut().unwrap().chat.is_main = false;
        assert_eq!(
            state.image_attach_disabled_reason(),
            Some("이전 대화 아카이브는 읽기 전용이에요")
        );
    }

    #[test]
    fn should_auto_open_draft_panel_gates_correctly() {
        assert!(should_auto_open_draft_panel(false, true, "key-1", ""));
        assert!(!should_auto_open_draft_panel(false, true, "key-1", "key-1"));
        assert!(should_auto_open_draft_panel(false, true, "key-2", "key-1"));
        assert!(!should_auto_open_draft_panel(true, true, "key-2", "key-1"));
        assert!(!should_auto_open_draft_panel(false, false, "key-2", "key-1"));
        assert!(!should_auto_open_draft_panel(false, true, "", ""));
    }

    #[test]
    fn draft_panel_tracking_records_new_draft_and_resets_cleanly() {
        let mut state = sample_state_with_busy_thread("gc-1");
        let draft = ProjectDraft {
            name: Some("Demo App".to_string()),
            id: Some("demo-app".to_string()),
            ..ProjectDraft::default()
        };
        if let Some(t) = state.thread.as_mut() {
            t.chat.is_main = true;
            t.draft = Some(draft.clone());
        }
        assert!(state.record_auto_open_draft_if_new());
        assert!(state.pending_auto_open_draft.is_some());
        assert!(!state.record_auto_open_draft_if_new());

        state.draft_panel_open = true;
        state.pending_auto_open_draft = Some(draft.clone());
        let saved_key = state.last_auto_opened_draft_key.clone();
        state.close_draft_panel_for_navigation();
        assert!(!state.draft_panel_open);
        assert!(state.pending_auto_open_draft.is_none());
        assert_eq!(state.last_auto_opened_draft_key, saved_key);
        // Returning to main with the same draft must not auto-reopen or overwrite edits.
        assert!(!state.record_auto_open_draft_if_new());

        state.draft_panel_open = true;
        state.pending_auto_open_draft = Some(draft);
        state.reset_draft_panel_tracking();
        assert!(!state.draft_panel_open);
        assert!(state.pending_auto_open_draft.is_none());
        assert!(state.last_auto_opened_draft_key.is_empty());
        // After a full reset (e.g. new topic), the same draft key may auto-open again.
        assert!(state.record_auto_open_draft_if_new());
    }

    #[test]
    fn classify_global_message_attachments_separates_images_svg_html_and_files() {
        let attachments = vec![
            ChatAttachment {
                name: "shot.png".to_string(),
                url: "/files/shot.png".to_string(),
                size: 100,
                content_type: "image/png".to_string(),
                image: true,
            },
            ChatAttachment {
                name: "diagram.svg".to_string(),
                url: "/files/diagram.svg".to_string(),
                size: 200,
                content_type: "image/svg+xml".to_string(),
                image: false,
            },
            ChatAttachment {
                name: "broken.svg".to_string(),
                url: "/files/broken.svg".to_string(),
                size: 200,
                content_type: "image/svg+xml".to_string(),
                image: false,
            },
            ChatAttachment {
                name: "mockup.html".to_string(),
                url: "/files/mockup.html".to_string(),
                size: 500,
                content_type: "text/html".to_string(),
                image: false,
            },
            ChatAttachment {
                name: "notes.txt".to_string(),
                url: "/files/notes.txt".to_string(),
                size: 50,
                content_type: "text/plain".to_string(),
                image: false,
            },
        ];
        let mut svg_cache = HashMap::new();
        svg_cache.insert(
            "/files/diagram.svg".to_string(),
            CachedSvgPreview::Loading,
        );
        svg_cache.insert(
            "/files/broken.svg".to_string(),
            CachedSvgPreview::Fallback("parse error".to_string()),
        );
        let classified = classify_global_message_attachments(&attachments, &svg_cache);
        assert_eq!(classified.images.len(), 1);
        assert_eq!(classified.images[0].name, "shot.png");
        assert_eq!(classified.svg_inline.len(), 1);
        assert_eq!(classified.svg_inline[0].name, "diagram.svg");
        assert_eq!(classified.artifact_cards.len(), 2);
        assert_eq!(classified.artifact_cards[0].name, "broken.svg");
        assert_eq!(classified.artifact_cards[1].name, "mockup.html");
        assert_eq!(classified.other_files.len(), 1);
        assert_eq!(classified.other_files[0].name, "notes.txt");

        // Uncached SVG falls back to artifact card until fetch starts.
        let uncached = classify_global_message_attachments(&attachments, &HashMap::new());
        assert_eq!(uncached.svg_inline.len(), 0);
        assert_eq!(uncached.artifact_cards.len(), 3);
    }

    #[test]
    fn artifact_preview_request_slot_tracks_and_invalidates() {
        let mut state = sample_state_with_busy_thread("gc-1");
        let tok1 = state.begin_artifact_preview_request(
            "/files/a.html",
            ArtifactPreviewLoadingTarget::InAppWebView,
        );
        assert!(state.is_artifact_preview_loading(
            "/files/a.html",
            Some(ArtifactPreviewLoadingTarget::InAppWebView)
        ));
        assert!(!state.is_artifact_preview_loading(
            "/files/a.html",
            Some(ArtifactPreviewLoadingTarget::ExternalBrowser)
        ));
        assert!(state.is_artifact_preview_request_current(
            Some("prof-1"),
            "prof-1",
            Some("gc-1"),
            tok1
        ));

        let tok2 = state.begin_artifact_preview_request(
            "/files/b.html",
            ArtifactPreviewLoadingTarget::ExternalBrowser,
        );
        assert!(!state.is_artifact_preview_request_current(
            Some("prof-1"),
            "prof-1",
            Some("gc-1"),
            tok1
        ));
        assert!(state.is_artifact_preview_request_current(
            Some("prof-1"),
            "prof-1",
            Some("gc-1"),
            tok2
        ));
        state.finish_artifact_preview_request(tok2);
        assert!(!state.is_artifact_preview_loading("/files/b.html", None));
    }
}
