use crate::clarify_card::{
    ClarifyTarget, ClarifyUiState, render_clarify_card, render_clarify_pending_card,
    resolve_project_clarify_mode,
};
use crate::context_menu::{
    CodeBlockMenuContext, ConversationMenuTarget, TextInputTarget,
    build_artifact_attachment_menu_items, build_chat_message_menu_items,
    build_conversation_item_menu_items, build_file_attachment_menu_items,
    build_image_attachment_menu_items, with_text_input_context_menu,
};
use crate::shell::DesktopShell;
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{
    PendingInputSync, PillTone, format_relative_time, pill_badge, selectable_code_block,
    text_secondary_size,
};
use chrono::Local;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{
    Disableable as _, IconName, InteractiveElementExt as _, Sizable as _, StyledExt as _, h_flex,
    v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, ExternalPaths, Image, ImageFormat, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, ObjectFit, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, hsla, img, point,
    prelude::FluentBuilder as _, px, relative, rems,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::task::AbortHandle;
use tp_core::{
    AgentConf, AgentModelsState, CHAT_BUBBLE_MAX_WIDTH_RATIO, ChatAttachment, ChatBubbleAlignment,
    ChatDraftKey, ChatDraftStore, ChatDraftTarget, ChatEffectiveAgent, ChatLiveTurn, ChatMessage,
    ChatMessagesResponse, ChatScrollAction, ChatScrollTracker, ChatSearchResult,
    ChatStreamConnection, ChatToolStatus, ConfigState, Conversation, DraftAttachment, GlobalConf,
    HtmlArtifactKind, MarkdownSegment, PROJECT_MEMORY_MAX_CHARS, Project, RequestSeq, RequestSlot,
    RequestToken, ServerProfile, archived_conversations, chat_bubble_alignment,
    encode_hash_segment, filter_and_group_conversations, format_artifact_size, html_artifact_kind,
    is_html_artifact_attachment, new_chat_repo_path_ok, parse_clarify_blocks,
    parse_clarify_blocks_with_streaming, parse_markdown_segments,
    parse_search_snippet_highlights, profile_web_url, project_supports_new_chat_repo_picker,
    resolve_new_chat_repo,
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

#[derive(Debug, Clone)]
pub enum CachedAttachmentImage {
    Loading,
    Ready {
        image: Arc<Image>,
        bytes: Vec<u8>,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub enum CachedArtifactSource {
    Loading,
    Ready(String),
    Error(String),
}

#[derive(Debug, Clone)]
pub enum CachedSvgPreview {
    Loading,
    Ready {
        image: Arc<Image>,
        #[allow(dead_code)]
        width: u32,
        #[allow(dead_code)]
        height: u32,
    },
    #[allow(dead_code)]
    Fallback(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SvgInlineDisplay {
    Loading,
    InlinePreview,
    FallbackCard,
}

pub fn resolve_svg_inline_display(cached: Option<&CachedSvgPreview>) -> SvgInlineDisplay {
    match cached {
        Some(CachedSvgPreview::Ready { .. }) => SvgInlineDisplay::InlinePreview,
        Some(CachedSvgPreview::Loading) => SvgInlineDisplay::Loading,
        Some(CachedSvgPreview::Fallback(_)) | None => SvgInlineDisplay::FallbackCard,
    }
}

#[derive(Debug, Clone)]
pub struct ImageViewerEntry {
    pub url: String,
    pub name: String,
    pub image: Arc<Image>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct ImageViewerModal {
    pub items: Vec<ImageViewerEntry>,
    pub index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MainComposerBtwAction {
    Ignore,
    OpenOnly,
    OpenAndSend(String),
    RejectBusy,
}

#[derive(Debug, Clone, Default)]
pub struct MemoryModalState {
    pub open: bool,
    pub project_id: Option<String>,
    pub req: RequestSeq,
    pub loading: bool,
    pub loaded: bool,
    pub saving: bool,
    pub content: String,
    pub max_length: usize,
    pub updated_at: Option<String>,
    pub updated_by: Option<String>,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub input_sync: PendingInputSync,
}

impl MemoryModalState {
    pub fn effective_max_length(&self) -> usize {
        if self.max_length == 0 {
            PROJECT_MEMORY_MAX_CHARS
        } else {
            self.max_length
        }
    }

    pub fn char_count(&self) -> usize {
        self.content.chars().count()
    }

    pub fn is_over_limit(&self) -> bool {
        self.char_count() > self.effective_max_length()
    }

    pub fn load_failed(&self) -> bool {
        !self.loading && !self.loaded
    }

    pub fn can_save(&self) -> bool {
        self.open && self.loaded && !self.loading && !self.saving && !self.is_over_limit()
    }

    pub fn reset(&mut self) {
        self.open = false;
        self.project_id = None;
        self.req.invalidate();
        self.loading = false;
        self.loaded = false;
        self.saving = false;
        self.content.clear();
        self.max_length = PROJECT_MEMORY_MAX_CHARS;
        self.updated_at = None;
        self.updated_by = None;
        self.error = None;
        self.notice = None;
        self.input_sync.reset();
    }
}

#[derive(Debug, Clone, Default)]
pub struct SearchModalState {
    pub open: bool,
    pub project_id: Option<String>,
    pub query: String,
    pub loading: bool,
    pub error: Option<String>,
    pub results: Vec<ChatSearchResult>,
    pub searched: bool,
    pub req: RequestSeq,
}

impl SearchModalState {
    pub fn reset(&mut self) {
        self.open = false;
        self.project_id = None;
        self.query.clear();
        self.loading = false;
        self.error = None;
        self.results.clear();
        self.searched = false;
        self.req.invalidate();
    }
}

#[derive(Debug, Default)]
pub struct BtwPanelState {
    pub open: bool,
    pub project_id: Option<String>,
    pub session: RequestSeq,
    pub thread_id: Option<String>,
    pub mode: Option<String>,
    pub messages: Vec<ChatMessage>,
    pub live_turn: Option<ChatLiveTurn>,
    pub stream_abort: Option<AbortHandle>,
    pub stream: RequestSeq,
    pub sending: bool,
    pub stopping: bool,
    pub promoting_message_id: Option<i64>,
    pub promoted_message_ids: HashSet<i64>,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub scroll_handle: ScrollHandle,
}

impl BtwPanelState {
    pub fn abort_stream(&mut self) {
        self.stream.invalidate();
        if let Some(handle) = self.stream_abort.take() {
            handle.abort();
        }
    }

    pub fn begin_stream(&mut self) -> RequestToken {
        if let Some(handle) = self.stream_abort.take() {
            handle.abort();
        }
        self.stream.begin()
    }

    pub fn is_busy(&self) -> bool {
        self.sending || self.live_turn.is_some()
    }

    pub fn is_busy_for_project(&self, project_id: &str) -> bool {
        self.project_id.as_deref() == Some(project_id) && self.is_busy()
    }

    pub fn can_send(&self) -> bool {
        self.open && self.project_id.is_some() && !self.is_busy()
    }

    pub fn reset(&mut self) {
        self.abort_stream();
        self.session.invalidate();
        self.open = false;
        self.project_id = None;
        self.thread_id = None;
        self.mode = None;
        self.messages.clear();
        self.live_turn = None;
        self.sending = false;
        self.stopping = false;
        self.promoting_message_id = None;
        self.promoted_message_ids.clear();
        self.error = None;
        self.notice = None;
        self.scroll_handle.set_offset(point(px(0.0), px(0.0)));
    }
}

pub fn image_format_from_mime_or_name(content_type: &str, name: &str) -> ImageFormat {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "image/png" => return ImageFormat::Png,
        "image/jpeg" | "image/jpg" => return ImageFormat::Jpeg,
        "image/webp" => return ImageFormat::Webp,
        "image/gif" => return ImageFormat::Gif,
        "image/bmp" => return ImageFormat::Bmp,
        "image/tiff" => return ImageFormat::Tiff,
        _ => {}
    }
    let lower = name.trim().to_ascii_lowercase();
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        ImageFormat::Jpeg
    } else if lower.ends_with(".webp") {
        ImageFormat::Webp
    } else if lower.ends_with(".gif") {
        ImageFormat::Gif
    } else if lower.ends_with(".bmp") {
        ImageFormat::Bmp
    } else {
        ImageFormat::Png
    }
}

pub fn build_draft_images(attachments: &[DraftAttachment]) -> Vec<Option<Arc<Image>>> {
    attachments
        .iter()
        .map(|d| {
            if d.is_image {
                let fmt = image_format_from_mime_or_name(&d.content_type, &d.name);
                Some(Arc::new(Image::from_bytes(fmt, d.bytes.clone())))
            } else {
                None
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactPreviewLoadingTarget {
    InAppWebView,
    ExternalBrowser,
}

#[derive(Debug, Default)]
pub struct ChatViewState {
    pub loaded_profile_id: Option<String>,
    pub projects_req: RequestSeq,
    pub pending_projects_target: Option<PendingProjectsTarget>,
    pub projects: Vec<Project>,
    pub projects_loading: bool,
    pub projects_error: Option<String>,
    pub selected_project_id: Option<String>,

    pub conversations_req: RequestSeq,
    pub pending_conversation_target: Option<String>,
    pub conversations: Vec<Conversation>,
    pub conversations_loading: bool,
    pub conversations_error: Option<String>,
    pub selected_conversation_id: Option<String>,
    pub main_conversation_id: Option<String>,
    pub main_req: RequestSeq,
    pub conversation_search_query: String,
    pub search_input_sync: PendingInputSync,
    /// True when the user explicitly clicked "새 대화" to compose a new (uncreated) thread.
    /// Prevents background conversation refreshes from auto-selecting the first existing thread.
    pub new_draft_mode: bool,

    pub resetting: bool,
    pub reset_notice: Option<String>,
    pub archive_modal_open: bool,
    pub memory_modal: MemoryModalState,
    pub search_modal: SearchModalState,
    pub btw: BtwPanelState,

    pub thread: Option<ChatMessagesResponse>,
    pub thread_loading: bool,
    pub thread_error: Option<String>,
    pub loading_older: bool,
    pub load_older_error: Option<String>,
    pub load_older_req: RequestSeq,

    pub live_turn: Option<ChatLiveTurn>,
    pub stream_abort: Option<AbortHandle>,
    pub fallback_poll_abort: Option<AbortHandle>,
    pub stream: RequestSeq,

    pub send_error: Option<String>,
    pub stopping: bool,

    // Per-conversation agent/model selector
    pub agent_picker_open: bool,
    pub agent_updating: bool,
    pub agent_req: RequestSeq,
    pub agent_error: Option<String>,

    // Conversation management (rename / delete)
    pub renaming_conversation_id: Option<String>,
    pub rename_busy: bool,
    pub confirm_delete_conversation_id: Option<String>,
    pub delete_busy: bool,

    // Isolated per-(profile, project, conversation | NewDraft) drafts & in-flight sends
    pub drafts: ChatDraftStore,
    pub active_draft_key: Option<ChatDraftKey>,
    pub composer_sync: PendingInputSync,

    // Active target's draft attachments & preview images (mirrored from `drafts`)
    pub draft_attachments: Vec<DraftAttachment>,
    pub draft_images: Vec<Option<Arc<Image>>>,

    // Remote attachment caches & modals
    pub cached_images: HashMap<String, CachedAttachmentImage>,
    pub cached_artifacts: HashMap<String, CachedArtifactSource>,
    pub cached_svg_previews: HashMap<String, CachedSvgPreview>,
    pub expanded_artifact_code: HashSet<String>,
    pub image_viewer: Option<ImageViewerModal>,
    pub attachment_notice: Option<String>,
    pub artifact_preview: RequestSlot<(String, ArtifactPreviewLoadingTarget)>,

    // Independent timeline scroll state & tail-following tracker
    pub timeline_scroll_handle: ScrollHandle,
    pub scroll_tracker: ChatScrollTracker,

    // Interactive clarify question card UI state
    pub clarify_ui: ClarifyUiState,
}

impl Drop for ChatViewState {
    fn drop(&mut self) {
        self.abort_stream();
        self.btw.abort_stream();
    }
}

impl ChatViewState {
    pub fn timeline_scroll_metrics(&self) -> (f32, f32) {
        let offset_y: f32 = self.timeline_scroll_handle.offset().y.into();
        let max_offset_y: f32 = self.timeline_scroll_handle.max_offset().y.into();
        (offset_y, max_offset_y)
    }

    pub fn apply_timeline_scroll_action(&mut self, action: ChatScrollAction) {
        match action {
            ChatScrollAction::KeepPosition => {}
            ChatScrollAction::ResetToTop => {
                self.timeline_scroll_handle
                    .set_offset(point(px(0.0), px(0.0)));
            }
            ChatScrollAction::ScrollToBottom => {
                self.timeline_scroll_handle.scroll_to_bottom();
            }
            ChatScrollAction::PreserveOffset { offset_y } => {
                self.timeline_scroll_handle
                    .set_offset(point(px(0.0), px(offset_y)));
            }
        }
    }

    pub fn abort_fallback_poll(&mut self) {
        if let Some(handle) = self.fallback_poll_abort.take() {
            handle.abort();
        }
    }

    pub fn abort_stream(&mut self) {
        self.stream.invalidate();
        if let Some(handle) = self.stream_abort.take() {
            handle.abort();
        }
        self.abort_fallback_poll();
    }

    pub fn begin_stream(&mut self) -> RequestToken {
        if let Some(handle) = self.stream_abort.take() {
            handle.abort();
        }
        self.abort_fallback_poll();
        self.stream.begin()
    }

    pub fn selected_project(&self) -> Option<&Project> {
        self.selected_project_id
            .as_deref()
            .and_then(|pid| self.projects.iter().find(|p| p.id == pid))
    }

    pub fn active_new_draft_repo(&self) -> Option<String> {
        let project = self.selected_project()?;
        let saved = self
            .active_draft_key
            .as_ref()
            .filter(|k| k.target == ChatDraftTarget::NewDraft)
            .and_then(|k| self.drafts.get(k))
            .and_then(|d| d.selected_repo.as_deref());
        resolve_new_chat_repo(project, saved)
    }

    pub fn active_new_draft_agent(&self) -> Option<AgentConf> {
        self.active_draft_key
            .as_ref()
            .filter(|k| k.target == ChatDraftTarget::NewDraft)
            .and_then(|k| self.drafts.get(k))
            .and_then(|d| d.selected_agent.as_ref())
            .and_then(AgentConf::normalized)
    }

    pub fn active_target_conversation_id(&self) -> Option<&str> {
        self.selected_conversation_id.as_deref().or_else(|| {
            (!self.new_draft_mode)
                .then_some(self.main_conversation_id.as_deref())
                .flatten()
        })
    }

    pub fn active_conversation(&self) -> Option<&Conversation> {
        let cid = self.active_target_conversation_id()?;
        if let Some(thread) = self.thread.as_ref().filter(|t| t.conversation.id == cid) {
            return Some(&thread.conversation);
        }
        self.conversations.iter().find(|c| c.id == cid)
    }

    pub fn active_agent_override(&self) -> Option<AgentConf> {
        if self.active_target_conversation_id().is_some() {
            self.active_conversation()
                .and_then(|c| c.agent.as_ref())
                .and_then(AgentConf::normalized)
        } else {
            self.active_new_draft_agent()
        }
    }

    pub fn effective_chat_agent(&self, global_conf: Option<&GlobalConf>) -> ChatEffectiveAgent {
        if self.active_target_conversation_id().is_some() {
            let conv = self.active_conversation();
            let override_conf = conv.and_then(|c| c.agent.as_ref()).and_then(AgentConf::normalized);
            if let Some(ov) = override_conf {
                if let Some(eff) = conv.and_then(|c| c.effective_agent.clone()) {
                    return eff;
                }
                if let Some(g) = global_conf {
                    return g.resolve_chat_agent(Some(&ov));
                }
                let tool = ov.tool.unwrap_or_default();
                let ultracode = ov.ultracode.unwrap_or(false) && tool == "claude";
                return ChatEffectiveAgent {
                    tool,
                    model: ov.model,
                    effort: ov.effort,
                    ultracode,
                };
            }
            if let Some(g) = global_conf {
                return g.resolve_chat_agent(None);
            }
            if let Some(eff) = conv.and_then(|c| c.effective_agent.clone()) {
                return eff;
            }
            return ChatEffectiveAgent {
                tool: conv.and_then(|c| c.tool.clone()).unwrap_or_default(),
                ..ChatEffectiveAgent::default()
            };
        }

        let ov = self.active_new_draft_agent();
        if let Some(g) = global_conf {
            return g.resolve_chat_agent(ov.as_ref());
        }
        if let Some(a) = ov {
            let tool = a.tool.unwrap_or_default();
            let ultracode = a.ultracode.unwrap_or(false) && tool == "claude";
            return ChatEffectiveAgent {
                tool,
                model: a.model,
                effort: a.effort,
                ultracode,
            };
        }
        ChatEffectiveAgent::default()
    }

    pub fn can_change_agent(&self) -> bool {
        self.selected_project_id.is_some()
            && (self.active_target_conversation_id().is_some() || self.new_draft_mode)
            && !self.is_viewing_archive()
            && !self.resetting
            && !self.agent_updating
            && !self.is_active_sending()
            && self.live_turn.is_none()
            && self.thread.as_ref().is_none_or(|t| t.busy.is_none())
    }

    pub fn apply_conversation_agent_updated(&mut self, updated: &Conversation) {
        if let Some(thread) = self.thread.as_mut()
            && thread.conversation.id == updated.id
        {
            thread.conversation.agent = updated.agent.clone();
            thread.conversation.effective_agent = updated.effective_agent.clone();
            if updated.tool.is_some() {
                thread.conversation.tool = updated.tool.clone();
            }
        }
        if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == updated.id) {
            conv.agent = updated.agent.clone();
            conv.effective_agent = updated.effective_agent.clone();
            if updated.tool.is_some() {
                conv.tool = updated.tool.clone();
            }
        }
    }

    pub fn is_active_sending(&self) -> bool {
        self.active_draft_key
            .as_ref()
            .is_some_and(|key| self.drafts.is_sending(key))
    }

    pub fn is_viewing_archive(&self) -> bool {
        let Some(cid) = self.selected_conversation_id.as_deref() else {
            return false;
        };
        if let Some(thread) = self.thread.as_ref().filter(|t| t.conversation.id == cid) {
            return !thread.conversation.is_main;
        }
        if let Some(conv) = self.conversations.iter().find(|c| c.id == cid) {
            return !conv.is_main;
        }
        self.main_conversation_id
            .as_deref()
            .is_some_and(|main_id| main_id != cid)
    }

    pub fn archived_count(&self) -> usize {
        archived_conversations(&self.conversations).len()
    }

    pub fn can_reset(&self) -> bool {
        self.selected_project_id.is_some()
            && !self.is_viewing_archive()
            && !self.resetting
            && !self.agent_updating
            && !self.is_active_sending()
            && self.live_turn.is_none()
    }

    pub fn plan_main_composer_btw(&self, btw_question: &str) -> MainComposerBtwAction {
        let Some(project_id) = self.selected_project_id.as_deref() else {
            return MainComposerBtwAction::Ignore;
        };
        if btw_question.is_empty() {
            return MainComposerBtwAction::OpenOnly;
        }
        if self.btw.is_busy_for_project(project_id) {
            return MainComposerBtwAction::RejectBusy;
        }
        MainComposerBtwAction::OpenAndSend(btw_question.to_string())
    }

    pub fn can_send(&self) -> bool {
        if self.selected_project_id.is_none()
            || self.is_viewing_archive()
            || self.resetting
            || self.agent_updating
            || self.is_active_sending()
            || self.live_turn.is_some()
        {
            return false;
        }
        if self.selected_conversation_id.is_none()
            && let Some(project) = self.selected_project()
            && project_supports_new_chat_repo_picker(project)
        {
            return new_chat_repo_path_ok(project, self.active_new_draft_repo().as_deref());
        }
        true
    }

    pub fn can_accept_file_drop(&self) -> bool {
        self.can_send()
            && self.image_viewer.is_none()
            && !self.memory_modal.open
            && !self.search_modal.open
            && !self.archive_modal_open
    }

    /// Flush the current composer text & attachments into the previous `active_draft_key`,
    /// switch `active_draft_key` to `next_key`, restore `draft_attachments` & `draft_images`,
    /// and mark `composer_sync` pending when the key changed.
    pub fn switch_active_draft(
        &mut self,
        next_key: Option<ChatDraftKey>,
        current_composer_text: &str,
    ) -> Option<String> {
        if self.active_draft_key == next_key {
            return None;
        }
        if !self.composer_sync.is_pending()
            && let Some(prev_key) = self.active_draft_key.clone()
        {
            self.drafts.save_composer(
                prev_key,
                current_composer_text.to_string(),
                self.draft_attachments.clone(),
            );
        }
        self.active_draft_key = next_key.clone();
        if let Some(key) = next_key.as_ref() {
            let draft = self.drafts.draft_or_default(key);
            self.draft_attachments = draft.attachments;
            self.draft_images = build_draft_images(&self.draft_attachments);
            self.composer_sync.mark_pending();
            Some(draft.text)
        } else {
            self.draft_attachments.clear();
            self.draft_images.clear();
            self.composer_sync.mark_pending();
            Some(String::new())
        }
    }

    /// Return the text that should currently be shown in the composer for `active_draft_key`.
    pub fn active_draft_text(&self) -> String {
        self.active_draft_key
            .as_ref()
            .and_then(|k| self.drafts.get(k))
            .map(|d| d.text.clone())
            .unwrap_or_default()
    }

    pub fn clear_pending_navigation(&mut self) {
        self.pending_projects_target = None;
        self.pending_conversation_target = None;
    }

    pub fn clear_older_pagination_state(&mut self) {
        self.load_older_req.invalidate();
        self.loading_older = false;
        self.load_older_error = None;
    }

    pub fn is_active_clarify_card_key(&self, card_key: &str) -> bool {
        if !self.can_send()
            || self.stopping
            || self.live_turn.is_some()
            || self.is_active_sending()
        {
            return false;
        }
        let Some(thread) = self.thread.as_ref() else {
            return false;
        };
        if thread.busy.is_some() {
            return false;
        }
        let Some(last) = thread.messages.last() else {
            return false;
        };
        if last.role != "assistant" || last.failed || last.text.is_none() {
            return false;
        }
        let conv_scope = self.selected_conversation_id.as_deref().unwrap_or("none");
        let prefix = format!("project:{conv_scope}:{}:", last.id);
        card_key.starts_with(&prefix)
    }

    pub fn clear_transient_ui(&mut self) {
        self.renaming_conversation_id = None;
        self.rename_busy = false;
        self.confirm_delete_conversation_id = None;
        self.delete_busy = false;
        self.image_viewer = None;
        self.attachment_notice = None;
        self.invalidate_artifact_preview_requests();
        self.expanded_artifact_code.clear();
        self.clarify_ui.reset();
        self.archive_modal_open = false;
        self.agent_picker_open = false;
        self.agent_updating = false;
        self.agent_req.invalidate();
        self.agent_error = None;
        self.clear_older_pagination_state();
        self.memory_modal.reset();
        self.search_modal.reset();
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
        event_profile_id: &str,
        event_conversation_id: Option<&str>,
        req_token: RequestToken,
    ) -> bool {
        active_profile_id == Some(event_profile_id)
            && self.selected_conversation_id.as_deref() == event_conversation_id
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
            (Some((loading_url, loading_target)), Some(expected)) => {
                loading_url == url && *loading_target == expected
            }
            (Some((loading_url, _)), None) => loading_url == url,
            (None, _) => false,
        }
    }

    pub fn begin_projects_load(
        &mut self,
        target_project_id: Option<String>,
        target_conversation_id: Option<String>,
        select_for_chat: bool,
    ) -> RequestToken {
        if select_for_chat || target_project_id.is_some() || target_conversation_id.is_some() {
            self.pending_projects_target = Some(PendingProjectsTarget {
                project_id: target_project_id,
                conversation_id: target_conversation_id,
                select_for_chat,
            });
        }
        let token = self.projects_req.begin();
        self.projects_loading = true;
        self.projects_error = None;
        token
    }

    pub fn resolve_projects_loaded(
        &mut self,
        active_profile_id: Option<&str>,
        event_profile_id: &str,
        req_token: RequestToken,
        route_chat_target: Option<(&str, Option<&str>)>,
        result: Result<Vec<Project>, String>,
    ) -> ProjectsLoadedAction {
        if active_profile_id != Some(event_profile_id) || !self.projects_req.is_current(req_token) {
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
                    self.invalidate_artifact_preview_requests();
                    if !self.conversation_search_query.is_empty() {
                        self.conversation_search_query.clear();
                        self.search_input_sync.mark_pending();
                    }
                    self.pending_conversation_target = None;
                    self.thread = None;
                    self.clear_older_pagination_state();
                    let action = self.scroll_tracker.reset();
                    self.apply_timeline_scroll_action(action);
                    ProjectsLoadedAction::ClearSelection
                }
            }
            Err(err) => {
                self.projects_error = Some(err);
                ProjectsLoadedAction::None
            }
        }
    }

    pub fn begin_conversations_load(
        &mut self,
        target_conversation_id: Option<String>,
    ) -> RequestToken {
        if target_conversation_id.is_some() {
            self.pending_conversation_target = target_conversation_id;
        }
        let token = self.conversations_req.begin();
        self.conversations_loading = true;
        self.conversations_error = None;
        token
    }

    pub fn resolve_conversations_loaded(
        &mut self,
        active_profile_id: Option<&str>,
        event_profile_id: &str,
        project_id: &str,
        req_token: RequestToken,
        on_project_chat: bool,
        result: Result<Vec<Conversation>, String>,
    ) -> ConversationsLoadedAction {
        if active_profile_id != Some(event_profile_id)
            || self.selected_project_id.as_deref() != Some(project_id)
            || !self.conversations_req.is_current(req_token)
        {
            return ConversationsLoadedAction::Ignore;
        }
        self.conversations_loading = false;
        match result {
            Ok(convs) => {
                self.conversations_error = None;
                let target_conversation_id = self.pending_conversation_target.take();
                let stay_in_new_draft = target_conversation_id.is_none()
                    && self.selected_conversation_id.is_none()
                    && self.new_draft_mode;
                let chosen = if stay_in_new_draft {
                    None
                } else {
                    target_conversation_id
                        .filter(|cid| convs.iter().any(|c| c.id == *cid))
                        .or_else(|| {
                            self.selected_conversation_id
                                .clone()
                                .filter(|cid| convs.iter().any(|c| c.id == *cid))
                        })
                        .or_else(|| convs.iter().find(|c| c.is_main).map(|c| c.id.clone()))
                };
                if let Some(main_conv) = convs.iter().find(|c| c.is_main) {
                    self.main_conversation_id = Some(main_conv.id.clone());
                }
                self.conversations = convs;
                if stay_in_new_draft {
                    ConversationsLoadedAction::None
                } else if let Some(cid) = chosen {
                    let needs_load = self.selected_conversation_id.as_deref()
                        != Some(cid.as_str())
                        || self.thread.is_none();
                    if needs_load && on_project_chat {
                        ConversationsLoadedAction::SelectConversation(cid)
                    } else {
                        ConversationsLoadedAction::None
                    }
                } else if self.conversations.is_empty() && self.main_conversation_id.is_none() {
                    self.abort_stream();
                    self.selected_conversation_id = None;
                    self.invalidate_artifact_preview_requests();
                    self.thread = None;
                    self.clear_older_pagination_state();
                    self.live_turn = None;
                    let action = self.scroll_tracker.reset();
                    self.apply_timeline_scroll_action(action);
                    ConversationsLoadedAction::ClearConversation
                } else {
                    // Main conversation is already known (e.g. created by GET /api/chat/main
                    // while GET /api/chat/conversations was still in flight) or legacy archives
                    // exist while GET /api/chat/main is still being fetched.
                    ConversationsLoadedAction::None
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
        self.projects_req.invalidate();
        self.pending_projects_target = None;
        self.projects.clear();
        self.projects_loading = false;
        self.projects_error = None;
        self.selected_project_id = None;
        self.conversations_req.invalidate();
        self.pending_conversation_target = None;
        self.conversations.clear();
        self.conversations_loading = false;
        self.conversations_error = None;
        self.selected_conversation_id = None;
        self.main_conversation_id = None;
        self.main_req.invalidate();
        self.conversation_search_query.clear();
        self.search_input_sync.clear_pending();
        self.new_draft_mode = false;
        self.resetting = false;
        self.reset_notice = None;
        self.archive_modal_open = false;
        self.agent_picker_open = false;
        self.agent_updating = false;
        self.agent_req.invalidate();
        self.agent_error = None;
        self.load_older_req.invalidate();
        self.loading_older = false;
        self.load_older_error = None;
        self.memory_modal.reset();
        self.search_modal.reset();
        self.btw.reset();
        self.thread = None;
        self.thread_loading = false;
        self.clear_older_pagination_state();
        self.thread_error = None;
        self.live_turn = None;
        self.send_error = None;
        self.stopping = false;
        self.renaming_conversation_id = None;
        self.rename_busy = false;
        self.confirm_delete_conversation_id = None;
        self.delete_busy = false;
        self.active_draft_key = None;
        self.composer_sync.mark_pending();
        self.draft_attachments.clear();
        self.draft_images.clear();
        self.cached_images.clear();
        self.cached_artifacts.clear();
        self.cached_svg_previews.clear();
        self.expanded_artifact_code.clear();
        self.image_viewer = None;
        self.attachment_notice = None;
        self.invalidate_artifact_preview_requests();
        self.clarify_ui.reset();
        let action = self.scroll_tracker.reset();
        self.apply_timeline_scroll_action(action);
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
    let copied_code_block_key = shell.copied_code_block.active_key();

    let can_accept_drop = shell.can_handle_chat_file_drop();

    // Single main timeline (or read-only archived conversation)
    let thread_pane = render_thread_pane(
        state,
        shell.global_settings_state.config.as_ref(),
        shell.global_settings_state.agent_models.as_ref(),
        web_url.clone(),
        composer_input,
        &shell.chat_rename_input,
        &theme,
        copied_code_block_key,
        can_accept_drop,
        cx,
    );

    let btw_panel = state.btw.open.then(|| {
        render_btw_side_panel(
            state,
            &shell.chat_btw_input,
            web_url.as_deref(),
            &theme,
            copied_code_block_key,
            cx,
        )
    });

    h_flex()
        .items_stretch()
        .flex_1()
        .size_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .bg(palette.background)
        .child(thread_pane)
        .when_some(btw_panel, |row, panel| row.child(panel))
        .into_any_element()
}

fn render_btw_side_panel(
    state: &ChatViewState,
    btw_input: &Entity<TextareaState>,
    web_url: Option<&str>,
    theme: &TpTheme,
    copied_code_block_key: Option<&str>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let btw = &state.btw;
    let btw_scope = format!(
        "btw:{}:{}",
        btw.project_id.as_deref().unwrap_or("none"),
        btw.session.current()
    );
    let is_streaming = btw.live_turn.is_some();
    let can_send = btw.can_send();

    let mode_badge = btw.mode.as_deref().map(|mode| {
        let label = match mode {
            "fork" => "포크 세션",
            "lightweight" => "경량 컨텍스트",
            other => other,
        };
        pill_badge(label, PillTone::Info, &palette, None)
    });

    let mut body = v_flex()
        .w_full()
        .min_w_0()
        .flex_none()
        .h_auto()
        .min_h_full()
        .p_4()
        .gap_3();

    if let Some(err) = &btw.error {
        body = body.child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.danger.s200)
                .bg(palette.danger.s50)
                .px_3()
                .py_2()
                .text_xs()
                .text_color(palette.danger.s800)
                .child(err.clone()),
        );
    }

    if let Some(notice) = &btw.notice {
        body = body.child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.info.s200)
                .bg(palette.info.s50)
                .px_3()
                .py_1p5()
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.info.s800)
                        .child(notice.clone()),
                )
                .child(
                    Button::new("chat-btw-notice-close")
                        .ghost()
                        .small()
                        .label("닫기")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.chat_state.btw.notice = None;
                            cx.notify();
                        })),
                ),
        );
    }

    let visible_messages: Vec<&ChatMessage> = btw
        .messages
        .iter()
        .filter(|m| should_render_thread_message(m, is_streaming))
        .collect();

    if visible_messages.is_empty() && !is_streaming {
        body = body.child(
            div()
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.background)
                .p_4()
                .text_xs()
                .text_color(palette.text_muted)
                .child("메인 타임라인 흐름을 깨지 않고 짧은 질문이나 확인을 주고받을 수 있어요. 닫으면 임시 대화는 자동으로 정리되며, 필요한 답변은 '메모리에 반영'할 수 있어요."),
        );
    } else {
        for (idx, msg) in visible_messages.into_iter().enumerate() {
            let is_user = msg.role == "user";
            let body_text = msg.text.as_deref().unwrap_or("");
            let msg_id = msg.id;
            let is_promoting = btw.promoting_message_id == Some(msg_id);
            let is_promoted = btw.promoted_message_ids.contains(&msg_id);
            let can_promote = !is_user
                && !msg.failed
                && !body_text.trim().is_empty()
                && btw.promoting_message_id.is_none();

            let msg_raw_md = body_text.to_string();
            let msg_ctx_spec = MessageContextMenuSpec {
                raw_markdown: body_text,
                allow_btw: false,
                btw_enabled: false,
            };

            let bubble = v_flex()
                .w_full()
                .min_w_0()
                .gap_1p5()
                .rounded_xl()
                .border_1()
                .border_color(if msg.failed {
                    palette.danger.s200
                } else if is_user {
                    palette.primary_scale.s200
                } else {
                    palette.border
                })
                .bg(if msg.failed {
                    palette.danger.s50
                } else if is_user {
                    palette.primary_scale.s50
                } else {
                    palette.background
                })
                .p_3()
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        this.open_context_menu(
                            ev.position,
                            build_chat_message_menu_items(&msg_raw_md, None, false, false),
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(if is_user {
                                    palette.primary
                                } else {
                                    palette.text_main
                                })
                                .child(if is_user { "나" } else { "에이전트 (/btw)" }),
                        )
                        .child(
                            div()
                                .text_size(rems(0.7))
                                .text_color(palette.text_muted)
                                .child(format_relative_time(&msg.ts)),
                        ),
                )
                .child(render_markdown_body(
                    v_flex().w_full().min_w_0().gap_2(),
                    &btw_scope,
                    "chat-btw-msg",
                    idx * 1000,
                    body_text,
                    msg_ctx_spec,
                    web_url,
                    theme,
                    copied_code_block_key,
                    cx,
                ))
                .when(!is_user && !msg.failed && !body_text.trim().is_empty(), |col| {
                    col.child(
                        h_flex()
                            .justify_end()
                            .items_center()
                            .gap_1p5()
                            .pt_1()
                            .child(if is_promoted {
                                pill_badge("메모리에 반영됨", PillTone::Success, &palette, None)
                                    .into_any_element()
                            } else {
                                Button::new(("chat-btw-promote", idx))
                                    .secondary()
                                    .small()
                                    .loading(is_promoting)
                                    .disabled(!can_promote)
                                    .label("메모리에 반영")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.promote_btw_message(msg_id, cx);
                                    }))
                                    .into_any_element()
                            }),
                    )
                });

            body = body.child(bubble);
        }
    }

    if let Some(live) = &btw.live_turn {
        let live_raw_md = live.text.clone();
        let live_ctx_spec = MessageContextMenuSpec {
            raw_markdown: &live.text,
            allow_btw: false,
            btw_enabled: false,
        };
        body = body.child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .rounded_xl()
                .border_1()
                .border_color(palette.primary_scale.s200)
                .bg(palette.background)
                .p_3()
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
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(palette.primary)
                                        .child("에이전트 (/btw)"),
                                )
                                .child(pill_badge(
                                    live.connection.label(),
                                    PillTone::Info,
                                    &palette,
                                    None,
                                )),
                        )
                        .child(
                            Button::new("chat-btw-live-stop")
                                .danger()
                                .outline()
                                .small()
                                .loading(btw.stopping)
                                .disabled(btw.stopping)
                                .label("중지")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.stop_btw_turn(cx);
                                })),
                        ),
                )
                .when_some(live.status.as_ref(), |col, st| {
                    let text = if st.detail.trim().is_empty() {
                        st.phase.label().to_string()
                    } else {
                        format!("{} — {}", st.phase.label(), st.detail)
                    };
                    col.child(
                        div()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .child(text),
                    )
                })
                .child(if live.text.trim().is_empty() {
                    div()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child("응답을 생성하고 있어요…")
                        .into_any_element()
                } else {
                    render_markdown_body(
                        v_flex().w_full().min_w_0().gap_2(),
                        &btw_scope,
                        "chat-btw-live-text",
                        0,
                        &live.text,
                        live_ctx_spec,
                        web_url,
                        theme,
                        copied_code_block_key,
                        cx,
                    )
                    .into_any_element()
                }),
        );
    }

    let messages_scroll = div()
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .id("chat-btw-scroll")
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&btw.scroll_handle)
                .lock_scroll_axis()
                .child(body),
        )
        .vertical_scrollbar(&btw.scroll_handle);

    v_flex()
        .w(rems(26.0))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .overflow_hidden()
        .border_l_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .child(
            h_flex()
                .flex_shrink_0()
                .justify_between()
                .items_center()
                .gap_2()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(palette.border)
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child("/btw 임시 질문"),
                        )
                        .when_some(mode_badge, |row, badge| row.child(badge)),
                )
                .child(
                    Button::new("chat-btw-close")
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .tooltip("임시 패널 닫기 (Esc)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_btw_panel(window, cx);
                        })),
                ),
        )
        .child(messages_scroll)
        .child(
            v_flex()
                .flex_shrink_0()
                .gap_2()
                .p_3()
                .border_t_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .child(with_text_input_context_menu(
                    TextInputTarget::ChatBtwComposer,
                    Textarea::new(btw_input).h(rems(4.5)),
                    cx,
                ))
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(rems(0.7))
                                .text_color(palette.text_muted)
                                .child("닫으면 임시 대화 정리 · Esc"),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .when(is_streaming, |row| {
                                    row.child(
                                        Button::new("chat-btw-stop-btn")
                                            .danger()
                                            .outline()
                                            .small()
                                            .loading(btw.stopping)
                                            .disabled(btw.stopping)
                                            .label("중지")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.stop_btw_turn(cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("chat-btw-send-btn")
                                        .primary()
                                        .small()
                                        .loading(btw.sending)
                                        .disabled(!can_send)
                                        .label("전송")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.submit_btw_composer(window, cx);
                                        })),
                                ),
                        ),
                ),
        )
        .into_any_element()
}

pub fn render_chat_memory_modal(
    state: &ChatViewState,
    memory_input: &Entity<TextareaState>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let mem = &state.memory_modal;
    let project_name = mem
        .project_id
        .as_deref()
        .and_then(|pid| state.projects.iter().find(|p| p.id == pid))
        .map(|p| p.name.clone())
        .or_else(|| mem.project_id.clone())
        .unwrap_or_else(|| "프로젝트".to_string());
    let max_len = mem.effective_max_length();
    let char_count = mem.char_count();
    let over_limit = mem.is_over_limit();
    let updated_meta = match (mem.updated_at.as_deref(), mem.updated_by.as_deref()) {
        (Some(ts), Some(by)) if !ts.is_empty() && !by.is_empty() => {
            Some(format!("마지막 수정: {} ({by})", format_relative_time(ts)))
        }
        (Some(ts), _) if !ts.is_empty() => {
            Some(format!("마지막 수정: {}", format_relative_time(ts)))
        }
        _ => None,
    };

    div()
        .id("chat-memory-modal-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0.0, 0.0, 0.0, 0.55))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.close_chat_memory_modal(cx);
            }),
        )
        .child(
            v_flex()
                .id("chat-memory-modal-card")
                .w(rems(42.0))
                .max_w(relative(0.92))
                .max_h(relative(0.86))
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
                                        .child(format!("{project_name} · 프로젝트 메모리")),
                                )
                                .child(pill_badge("상시 주입", PillTone::Info, palette, None)),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    Button::new("chat-memory-open-search")
                                        .secondary()
                                        .small()
                                        .icon(IconName::Search)
                                        .label("아카이브 검색")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.close_chat_memory_modal(cx);
                                            this.open_chat_search_modal(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("chat-memory-modal-close")
                                        .ghost()
                                        .small()
                                        .icon(IconName::Close)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_chat_memory_modal(cx);
                                        })),
                                ),
                        ),
                )
                .child(
                    v_flex()
                        .p_5()
                        .gap_3()
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child("이 프로젝트의 채팅 세션마다 자동으로 참고하는 상시 메모리예요. 결정사항·규칙·자주 쓰는 컨텍스트를 최대 4,000자까지 보관할 수 있어요."),
                        )
                        .when_some(mem.error.clone(), |col, err| {
                            col.child(
                                div()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(palette.danger.s200)
                                    .bg(palette.danger.s50)
                                    .px_3()
                                    .py_2()
                                    .text_xs()
                                    .text_color(palette.danger.s800)
                                    .child(err),
                            )
                        })
                        .when_some(mem.notice.clone(), |col, notice| {
                            col.child(
                                div()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(palette.success.s200)
                                    .bg(palette.success.s50)
                                    .px_3()
                                    .py_2()
                                    .text_xs()
                                    .text_color(palette.success.s800)
                                    .child(notice),
                            )
                        })
                        .child(if mem.loading {
                            div()
                                .py_8()
                                .text_center()
                                .text_sm()
                                .text_color(palette.text_muted)
                                .child("메모리를 불러오는 중…")
                                .into_any_element()
                        } else if mem.load_failed() {
                            v_flex()
                                .items_center()
                                .justify_center()
                                .gap_3()
                                .py_8()
                                .px_4()
                                .rounded_lg()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.background)
                                .child(
                                    div()
                                        .text_sm()
                                        .text_center()
                                        .text_color(palette.text_muted)
                                        .child("기존 메모리가 빈 값으로 덮어씌워지지 않도록 편집과 저장을 잠갔어요."),
                                )
                                .child(
                                    Button::new("chat-memory-retry")
                                        .secondary()
                                        .small()
                                        .label("다시 불러오기")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_chat_memory_modal(window, cx);
                                        })),
                                )
                                .into_any_element()
                        } else {
                            with_text_input_context_menu(
                                TextInputTarget::ChatMemory,
                                Textarea::new(memory_input).h(rems(18.0)),
                                cx,
                            )
                            .into_any_element()
                        })
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_muted)
                                        .child(updated_meta.unwrap_or_default()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(if mem.loaded && over_limit {
                                            palette.danger.s700
                                        } else {
                                            palette.text_muted
                                        })
                                        .child(if mem.loaded {
                                            format!("{char_count} / {max_len}자")
                                        } else {
                                            String::new()
                                        }),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .justify_end()
                        .items_center()
                        .gap_2()
                        .px_5()
                        .py_3()
                        .border_t_1()
                        .border_color(palette.border)
                        .child(
                            Button::new("chat-memory-cancel")
                                .secondary()
                                .disabled(mem.saving)
                                .label("닫기")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_chat_memory_modal(cx);
                                })),
                        )
                        .child(
                            Button::new("chat-memory-save")
                                .primary()
                                .loading(mem.saving)
                                .disabled(!mem.can_save())
                                .label("저장")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_chat_memory(cx);
                                })),
                        ),
                ),
        )
        .into_any_element()
}

pub fn render_chat_search_modal(
    state: &ChatViewState,
    fts_input: &Entity<InputState>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let search = &state.search_modal;
    let project_name = search
        .project_id
        .as_deref()
        .and_then(|pid| state.projects.iter().find(|p| p.id == pid))
        .map(|p| p.name.clone())
        .or_else(|| search.project_id.clone())
        .unwrap_or_else(|| "프로젝트".to_string());

    let mut results_list = v_flex()
        .id("chat-fts-results-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .p_4()
        .gap_2();

    if search.loading {
        results_list = results_list.child(
            div()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("검색하는 중…"),
        );
    } else if let Some(err) = &search.error {
        results_list = results_list.child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.danger.s200)
                .bg(palette.danger.s50)
                .px_3()
                .py_2()
                .text_xs()
                .text_color(palette.danger.s800)
                .child(err.clone()),
        );
    } else if !search.searched {
        results_list = results_list.child(
            div()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("메인 타임라인과 이전 대화 아카이브 전체에서 검색어를 입력하고 Enter를 누르세요."),
        );
    } else if search.results.is_empty() {
        results_list = results_list.child(
            div()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("일치하는 메시지가 없어요."),
        );
    } else {
        for (idx, item) in search.results.iter().enumerate() {
            let cid = item.conversation_id.clone();
            let title = if item.conversation_title.trim().is_empty() {
                "제목 없는 대화".to_string()
            } else {
                item.conversation_title.clone()
            };
            let role_label = match item.role.as_str() {
                "user" => "나",
                "assistant" => "에이전트",
                "compaction" => "대화 요약",
                "reset" => "새 주제",
                other => other,
            };
            let time_label = item
                .ts
                .as_deref()
                .map(format_relative_time)
                .unwrap_or_default();
            let snippet_parts = parse_search_snippet_highlights(&item.snippet);

            let mut snippet_row = h_flex().flex_wrap().gap_0p5().text_xs();
            for part in snippet_parts {
                if part.highlighted {
                    snippet_row = snippet_row.child(
                        div()
                            .px_0p5()
                            .rounded_sm()
                            .bg(palette.warning.s100)
                            .font_semibold()
                            .text_color(palette.text_main)
                            .child(part.text),
                    );
                } else {
                    snippet_row = snippet_row.child(
                        div()
                            .text_color(palette.text_muted)
                            .child(part.text),
                    );
                }
            }

            results_list = results_list.child(
                v_flex()
                    .id(("chat-fts-result", idx))
                    .cursor_pointer()
                    .gap_1p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.background)
                    .hover(|s| s.bg(palette.grey.s50))
                    .p_3()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_chat_search_result(cid.clone(), window, cx);
                    }))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(palette.text_main)
                                            .truncate()
                                            .child(title),
                                    )
                                    .child(if item.is_main {
                                        pill_badge("메인", PillTone::Primary, palette, None)
                                    } else {
                                        pill_badge("아카이브", PillTone::Warning, palette, None)
                                    })
                                    .child(pill_badge(role_label, PillTone::Neutral, palette, None)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(palette.text_muted)
                                    .child(time_label),
                            ),
                    )
                    .child(snippet_row),
            );
        }
    }

    div()
        .id("chat-search-modal-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0.0, 0.0, 0.0, 0.55))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.close_chat_search_modal(cx);
            }),
        )
        .child(
            v_flex()
                .id("chat-search-modal-card")
                .w(rems(42.0))
                .h(rems(34.0))
                .max_w(relative(0.92))
                .max_h(relative(0.86))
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
                            div()
                                .text_base()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(format!("{project_name} · 대화 통합 검색 (FTS5)")),
                        )
                        .child(
                            Button::new("chat-search-modal-close")
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_chat_search_modal(cx);
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_2()
                        .px_4()
                        .py_3()
                        .border_b_1()
                        .border_color(palette.border)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(with_text_input_context_menu(
                                    TextInputTarget::ChatFtsSearch,
                                    Input::new(fts_input),
                                    cx,
                                )),
                        )
                        .child(
                            Button::new("chat-fts-submit")
                                .primary()
                                .loading(search.loading)
                                .disabled(search.loading)
                                .label("검색")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_chat_fts_search(cx);
                                })),
                        ),
                )
                .child(results_list),
        )
        .into_any_element()
}

pub fn render_chat_archive_modal(
    state: &ChatViewState,
    search_input: &Entity<InputState>,
    rename_input: &Entity<InputState>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let archived: Vec<Conversation> = archived_conversations(&state.conversations)
        .into_iter()
        .cloned()
        .collect();
    let now = Local::now();
    let grouped = filter_and_group_conversations(
        &archived,
        &state.conversation_search_query,
        &now,
    );

    let mut list = v_flex()
        .id("chat-archive-list-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .p_4()
        .gap_2();

    if state.conversations_loading && archived.is_empty() {
        list = list.child(
            div()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("이전 대화를 불러오는 중…"),
        );
    } else if archived.is_empty() {
        list = list.child(
            div()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("보관된 이전 대화가 없어요."),
        );
    } else if grouped.is_empty() {
        list = list.child(
            div()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("일치하는 이전 대화가 없어요."),
        );
    } else {
        let mut item_idx = 0usize;
        for (group_idx, section) in grouped.into_iter().enumerate() {
            let mut group_col = v_flex().gap_1().child(
                div()
                    .px_2()
                    .when(group_idx > 0, |d| d.pt_2())
                    .pb_0p5()
                    .text_size(rems(0.72))
                    .font_semibold()
                    .text_color(palette.text_muted)
                    .child(section.group.label()),
            );

            for conv in section.items {
                let idx = item_idx;
                item_idx += 1;
                let cid = conv.id.clone();
                let cid_ctx = conv.id.clone();
                let cid_del = conv.id.clone();
                let active =
                    state.selected_conversation_id.as_deref() == Some(conv.id.as_str());
                let is_renaming =
                    state.renaming_conversation_id.as_deref() == Some(conv.id.as_str());
                let is_confirming_del =
                    state.confirm_delete_conversation_id.as_deref() == Some(conv.id.as_str());
                let title = if conv.title.trim().is_empty() {
                    "제목 없는 대화".to_string()
                } else {
                    conv.title.clone()
                };
                let title_ctx = title.clone();
                let time_label = format_relative_time(&conv.updated_at);
                let busy = state.rename_busy || state.delete_busy;

                if is_renaming {
                    group_col = group_col.child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap_1p5()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.primary_scale.s300)
                            .bg(palette.primary_scale.s50)
                            .px_3()
                            .py_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(with_text_input_context_menu(
                                        TextInputTarget::ChatRename,
                                        Input::new(rename_input),
                                        cx,
                                    )),
                            )
                            .child(
                                Button::new(("chat-archive-rename-save", idx))
                                    .primary()
                                    .small()
                                    .loading(state.rename_busy)
                                    .disabled(state.rename_busy)
                                    .label("저장")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_chat_rename(window, cx);
                                    })),
                            )
                            .child(
                                Button::new(("chat-archive-rename-cancel", idx))
                                    .ghost()
                                    .small()
                                    .disabled(state.rename_busy)
                                    .label("취소")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.chat_state.renaming_conversation_id = None;
                                        cx.notify();
                                    })),
                            ),
                    );
                    continue;
                }

                let mut item = v_flex()
                    .id(("chat-archive-item", idx))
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
                                    ConversationMenuTarget::ProjectArchive,
                                    &cid_ctx,
                                    &title_ctx,
                                    busy,
                                ),
                                window,
                                cx,
                            );
                            cx.stop_propagation();
                        }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_chat_archive_modal(cx);
                        this.select_chat_conversation(cid.clone(), cx);
                        this.sync_pending_chat_composer(window, cx);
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
                                div()
                                    .text_xs()
                                    .text_color(palette.text_muted)
                                    .child(time_label),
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
                    );

                if is_confirming_del {
                    item = item.child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .pt_1p5()
                            .mt_1()
                            .border_t_1()
                            .border_color(palette.border)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(palette.danger.s700)
                                    .child("이 대화를 삭제할까요?"),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .child(
                                        Button::new(("chat-archive-del-confirm", idx))
                                            .danger()
                                            .xsmall()
                                            .loading(state.delete_busy)
                                            .disabled(state.delete_busy)
                                            .label("삭제")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.delete_chat_conversation(cid_del.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(("chat-archive-del-cancel", idx))
                                            .secondary()
                                            .xsmall()
                                            .disabled(state.delete_busy)
                                            .label("취소")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.chat_state.confirm_delete_conversation_id =
                                                    None;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    );
                }

                group_col = group_col.child(item);
            }

            list = list.child(group_col);
        }
    }

    div()
        .id("chat-archive-modal-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0.0, 0.0, 0.0, 0.55))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.close_chat_archive_modal(cx);
            }),
        )
        .child(
            v_flex()
                .id("chat-archive-modal-card")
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
                                        .child("이전 대화 아카이브"),
                                )
                                .child(pill_badge("읽기 전용", PillTone::Warning, palette, None)),
                        )
                        .child(
                            Button::new("chat-archive-modal-close")
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_chat_archive_modal(cx);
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
                                .child(with_text_input_context_menu(
                                    TextInputTarget::ChatSearch,
                                    Input::new(search_input).small(),
                                    cx,
                                )),
                        )
                        .when(!state.conversation_search_query.is_empty(), |row| {
                            row.child(
                                Button::new("chat-archive-filter-clear")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Close)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_chat_search(window, cx);
                                    })),
                            )
                        }),
                )
                .child(list),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_thread_pane(
    state: &ChatViewState,
    config: Option<&ConfigState>,
    agent_models: Option<&AgentModelsState>,
    web_url: Option<String>,
    composer_input: &Entity<TextareaState>,
    rename_input: &Entity<InputState>,
    theme: &TpTheme,
    copied_code_block_key: Option<&str>,
    can_accept_drop: bool,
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

    let mut timeline_content = v_flex()
        .w_full()
        .min_w_0()
        .flex_none()
        .h_auto()
        .min_h_full()
        .p_6()
        .gap_4();

    if let Some(err) = &state.thread_error {
        timeline_content = timeline_content.child(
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

    if let Some(thread) = &state.thread
        && state.loading_older
        && thread.has_more
    {
        timeline_content = timeline_content.child(
            div()
                .w_full()
                .flex()
                .justify_center()
                .py_1p5()
                .text_xs()
                .text_color(palette.text_muted)
                .child("이전 대화 불러오는 중…"),
        );
    } else if let Some(err) = &state.load_older_error {
        let retry_err = err.clone();
        timeline_content = timeline_content.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .py_1p5()
                .text_xs()
                .text_color(palette.danger.s700)
                .child(format!("이전 대화를 불러오지 못했어요: {retry_err}"))
                .child(
                    div()
                        .id("chat-load-older-retry")
                        .cursor_pointer()
                        .rounded_md()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .px_2()
                        .py_0p5()
                        .text_xs()
                        .text_color(palette.text_main)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.load_older_chat_messages(cx);
                        }))
                        .child("다시 시도"),
                ),
        );
    }

    if state.thread_loading && state.thread.is_none() {
        timeline_content = timeline_content.child(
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
            timeline_content = timeline_content.child(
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
            let visible_len = visible_messages.len();
            let last_thread_msg_id = thread.messages.last().map(|m| m.id);
            let is_busy_or_sending = has_live_turn
                || state.is_active_sending()
                || state.stopping
                || thread.busy.is_some();
            for (msg_idx, msg) in visible_messages.into_iter().enumerate() {
                let is_last_message =
                    msg_idx + 1 == visible_len && last_thread_msg_id == Some(msg.id);
                timeline_content = timeline_content.child(render_chat_message(
                    msg_idx,
                    msg,
                    is_last_message,
                    is_busy_or_sending,
                    state,
                    web_url.as_deref(),
                    theme,
                    copied_code_block_key,
                    cx,
                ));
            }
        }
    } else if state.thread_error.is_none() {
        timeline_content = timeline_content.child(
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
        timeline_content = timeline_content.child(render_live_turn_bubble(
            live,
            state.stopping,
            state.selected_conversation_id.as_deref().unwrap_or("none"),
            web_url.as_deref(),
            theme,
            copied_code_block_key,
            cx,
        ));
    }

    let scroll_handle_for_prepaint = state.timeline_scroll_handle.clone();
    let expected_cid = state.selected_conversation_id.clone();
    let shell_weak = cx.entity().downgrade();
    let timeline_scroll_area = div()
        .id("chat-timeline-scroll")
        .size_full()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(&state.timeline_scroll_handle)
        .lock_scroll_axis()
        .child(timeline_content);

    let timeline = div()
        .relative()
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
                    this.handle_chat_timeline_layout_metrics(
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
        .vertical_scrollbar(&state.timeline_scroll_handle);

    let is_streaming = state.live_turn.is_some();
    let is_sending = state.is_active_sending();
    let is_archive = state.is_viewing_archive();
    let can_send = state.can_send();
    let can_reset = state.can_reset();
    let archived_count = state.archived_count();

    let global_conf = config.map(|c| &c.config.global);
    let agent_override = state.active_agent_override();
    let effective_agent = state.effective_chat_agent(global_conf);
    let is_custom_agent = agent_override.is_some();
    let can_change_agent = state.can_change_agent();
    let model_summary = effective_agent.summary_label();
    let model_button_label = if is_custom_agent {
        model_summary.clone()
    } else {
        format!("{model_summary} (기본)")
    };

    let available_tools: Vec<String> = config
        .map(|c| c.agents.clone())
        .filter(|list| !list.is_empty())
        .unwrap_or_else(|| {
            vec![
                "claude".to_string(),
                "codex".to_string(),
                "agy".to_string(),
            ]
        });
    let effective_tool = effective_agent.tool.clone();
    let models_for_tool = agent_models
        .and_then(|m| m.agent_models.get(&effective_tool))
        .cloned()
        .unwrap_or_default();
    let fallback_efforts = config
        .map(|c| c.agent_efforts.clone())
        .unwrap_or_default();
    let efforts_for_tool = agent_models
        .map(|m| {
            m.efforts_for(
                &effective_tool,
                effective_agent.model.as_deref(),
                &fallback_efforts,
            )
        })
        .unwrap_or_else(|| {
            fallback_efforts
                .get(&effective_tool)
                .cloned()
                .unwrap_or_default()
        });
    let default_efforts_for_tool = fallback_efforts
        .get(&effective_tool)
        .cloned()
        .unwrap_or_default();

    let agent_picker_panel = (state.agent_picker_open && !is_archive).then(|| {
        let mut panel = v_flex()
            .w_full()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .bg(palette.background)
            .px_3p5()
            .py_2p5()
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(palette.text_main)
                                    .child("대화 모델 설정"),
                            )
                            .child(pill_badge(
                                if is_custom_agent {
                                    "대화별 설정"
                                } else {
                                    "전역 대화 기본값"
                                },
                                if is_custom_agent {
                                    PillTone::Primary
                                } else {
                                    PillTone::Info
                                },
                                &palette,
                                None,
                            ))
                            .when(!can_change_agent && !state.agent_updating, |row| {
                                row.child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_muted)
                                        .child("응답 실행 중에는 변경할 수 없어요"),
                                )
                            }),
                    )
                    .child(
                        Button::new("chat-model-picker-close")
                            .ghost()
                            .small()
                            .label("닫기")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.chat_state.agent_picker_open = false;
                                cx.notify();
                            })),
                    ),
            );

        if let Some(err) = state.agent_error.clone() {
            panel = panel.child(
                div()
                    .rounded_md()
                    .border_1()
                    .border_color(palette.danger.s200)
                    .bg(palette.danger.s50)
                    .px_2p5()
                    .py_1p5()
                    .text_xs()
                    .text_color(palette.danger.s800)
                    .child(err),
            );
        }

        // Provider / tool row
        let tool_row = h_flex()
            .w_full()
            .items_center()
            .flex_wrap()
            .gap_1p5()
            .child(
                div()
                    .w(rems(3.5))
                    .text_xs()
                    .font_medium()
                    .text_color(palette.text_muted)
                    .child("제공사"),
            )
            .child({
                let btn = Button::new("chat-agent-tool-default")
                    .small()
                    .disabled(!can_change_agent)
                    .label("대화 기본값");
                let btn = if !is_custom_agent {
                    btn.primary()
                } else {
                    btn.secondary()
                };
                btn.on_click(cx.listener(|this, _, _, cx| {
                    this.select_chat_agent_tool(None, cx);
                }))
            })
            .children(available_tools.iter().map(|tool| {
                let selected = is_custom_agent && effective_tool == *tool;
                let tool_val = tool.clone();
                let btn = Button::new(format!("chat-agent-tool-{tool}"))
                    .small()
                    .disabled(!can_change_agent)
                    .label(tool.clone());
                let btn = if selected {
                    btn.primary()
                } else {
                    btn.secondary()
                };
                btn.on_click(cx.listener(move |this, _, _, cx| {
                    this.select_chat_agent_tool(Some(tool_val.clone()), cx);
                }))
            }));
        panel = panel.child(tool_row);

        // Model row
        if !models_for_tool.is_empty() {
            let cur_model = effective_agent.model.clone().unwrap_or_default();
            let default_efforts = default_efforts_for_tool.clone();
            let model_row = h_flex()
                .w_full()
                .items_center()
                .flex_wrap()
                .gap_1p5()
                .child(
                    div()
                        .w(rems(3.5))
                        .text_xs()
                        .font_medium()
                        .text_color(palette.text_muted)
                        .child("모델"),
                )
                .child({
                    let btn = Button::new("chat-agent-model-default")
                        .small()
                        .disabled(!can_change_agent)
                        .label("기본값");
                    let btn = if cur_model.is_empty() {
                        btn.primary()
                    } else {
                        btn.secondary()
                    };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        this.select_chat_agent_model(None, default_efforts.clone(), cx);
                    }))
                })
                .children(models_for_tool.iter().enumerate().map(|(idx, m)| {
                    let selected = cur_model == m.id;
                    let mid = m.id.clone();
                    let valid_efforts = if m.efforts.is_empty() {
                        default_efforts_for_tool.clone()
                    } else {
                        m.efforts.clone()
                    };
                    let btn = Button::new(("chat-agent-model-opt", idx))
                        .small()
                        .disabled(!can_change_agent)
                        .label(m.name.clone());
                    let btn = if selected {
                        btn.primary()
                    } else {
                        btn.secondary()
                    };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        this.select_chat_agent_model(
                            Some(mid.clone()),
                            valid_efforts.clone(),
                            cx,
                        );
                    }))
                }));
            panel = panel.child(model_row);
        }

        // Effort row
        if !efforts_for_tool.is_empty() {
            let cur_effort = effective_agent.effort.clone().unwrap_or_default();
            let effort_row = h_flex()
                .w_full()
                .items_center()
                .flex_wrap()
                .gap_1p5()
                .child(
                    div()
                        .w(rems(3.5))
                        .text_xs()
                        .font_medium()
                        .text_color(palette.text_muted)
                        .child("노력도"),
                )
                .child({
                    let btn = Button::new("chat-agent-effort-default")
                        .small()
                        .disabled(!can_change_agent)
                        .label("기본값");
                    let btn = if cur_effort.is_empty() {
                        btn.primary()
                    } else {
                        btn.secondary()
                    };
                    btn.on_click(cx.listener(|this, _, _, cx| {
                        this.select_chat_agent_effort(None, cx);
                    }))
                })
                .children(efforts_for_tool.iter().map(|ef| {
                    let selected = cur_effort == *ef;
                    let ef_val = ef.clone();
                    let btn = Button::new(format!("chat-agent-effort-{ef}"))
                        .small()
                        .disabled(!can_change_agent)
                        .label(ef.clone());
                    let btn = if selected {
                        btn.primary()
                    } else {
                        btn.secondary()
                    };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        this.select_chat_agent_effort(Some(ef_val.clone()), cx);
                    }))
                }));
            panel = panel.child(effort_row);
        }

        panel
    });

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
                            img(image)
                                .w(px(36.0))
                                .h(px(36.0))
                                .rounded_md()
                                .object_fit(ObjectFit::Cover),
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
                        Button::new(("chat-draft-remove", idx))
                            .ghost()
                            .small()
                            .icon(IconName::Close)
                            .disabled(is_sending)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_chat_draft_attachment(idx, cx);
                            })),
                    ),
            );
        }
        strip
    });

    let shell_weak_for_paste = cx.entity().downgrade();
    let drop_bg = palette.primary_scale.s50;
    let drop_border = palette.primary;
    let composer = v_flex()
        .flex_shrink_0()
        .gap_2p5()
        .border_t_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .when(can_accept_drop, |el| {
            el.group_drag_over::<ExternalPaths>("chat-drop-zone", move |style| style.bg(drop_bg))
        })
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
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.info.s800)
                            .child(notice),
                    )
                    .child(
                        Button::new("chat-notice-close")
                            .ghost()
                            .small()
                            .label("닫기")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.chat_state.attachment_notice = None;
                                cx.notify();
                            })),
                    ),
            )
        })
        .when_some(agent_picker_panel, |col, panel| col.child(panel))
        .when_some(draft_strip, |col, strip| col.child(strip))
        .child(with_text_input_context_menu(
            TextInputTarget::ChatComposer,
            Textarea::new(composer_input)
                .h(rems(5.5))
                .on_paste(move |item, _window, cx| {
                    if !crate::shell::clipboard_has_image(item) {
                        return false;
                    }
                    let _ = shell_weak_for_paste.update(cx, |this, cx| {
                        this.handle_chat_clipboard_image_paste(item, cx);
                    });
                    true
                }),
            cx,
        ))
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap_1p5()
                        .child(
                            Button::new("chat-attach-file")
                                .secondary()
                                .icon(IconName::Plus)
                                .disabled(!can_send)
                                .label("파일 첨부")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pick_chat_attachments(cx);
                                })),
                        )
                        .child(
                            Button::new("chat-btw-composer-btn")
                                .secondary()
                                .disabled(state.selected_project_id.is_none())
                                .label("/btw")
                                .tooltip("임시 사이드 패널 열기 (/btw <질문>)")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_btw_panel(window, cx);
                                })),
                        )
                        .child({
                            let btn = Button::new("chat-model-picker-toggle")
                                .loading(state.agent_updating)
                                .disabled(
                                    state.selected_project_id.is_none()
                                        || (!can_change_agent && !state.agent_picker_open),
                                )
                                .label(model_button_label)
                                .tooltip(if can_change_agent {
                                    "이 대화의 제공사·모델·노력도 선택"
                                } else {
                                    "응답 실행 중에는 모델을 변경할 수 없어요"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_chat_agent_picker(cx);
                                }));
                            if state.agent_picker_open {
                                btn.primary()
                            } else {
                                btn.secondary()
                            }
                        }),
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
                                    .label("응답 중지")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.stop_active_chat_turn(cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new("chat-send-btn")
                                .primary()
                                .loading(is_sending)
                                .disabled(!can_send)
                                .label("전송")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_chat_composer(window, cx);
                                })),
                        ),
                ),
        );

    let active_conv_id = state.selected_conversation_id.clone();
    let is_renaming = !state.archive_modal_open
        && active_conv_id
            .as_deref()
            .is_some_and(|cid| state.renaming_conversation_id.as_deref() == Some(cid));
    let is_confirming_delete = !state.archive_modal_open
        && active_conv_id
            .as_deref()
            .is_some_and(|cid| state.confirm_delete_conversation_id.as_deref() == Some(cid));
    let cid_for_rename = active_conv_id.clone();
    let cid_for_delete = active_conv_id.clone();
    let cid_for_delete_confirm = active_conv_id.clone();
    let current_title_for_rename = thread_title.clone();

    let active_new_repo = state.active_new_draft_repo();
    let multi_repo_picker = selected_project
        .filter(|p| state.selected_conversation_id.is_none() && project_supports_new_chat_repo_picker(p))
        .map(|project| {
            let repos = project.repos.clone();
            let active_repo_path_ok = new_chat_repo_path_ok(project, active_new_repo.as_deref());
            (repos, active_new_repo.clone(), active_repo_path_ok)
        });

    let archive_label = if archived_count > 0 {
        format!("이전 대화 ({archived_count})")
    } else {
        "이전 대화".to_string()
    };

    let header_bar = v_flex()
        .flex_shrink_0()
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .flex_wrap()
                .gap_2()
                .px_6()
                .py_3()
                .child(if is_renaming {
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(rems(20.0))
                                .child(with_text_input_context_menu(
                                    TextInputTarget::ChatRename,
                                    Input::new(rename_input),
                                    cx,
                                )),
                        )
                        .child(
                            Button::new("chat-rename-save")
                                .primary()
                                .loading(state.rename_busy)
                                .disabled(state.rename_busy)
                                .label("저장")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_chat_rename(window, cx);
                                })),
                        )
                        .child(
                            Button::new("chat-rename-cancel")
                                .secondary()
                                .disabled(state.rename_busy)
                                .label("취소")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.chat_state.renaming_conversation_id = None;
                                    cx.notify();
                                })),
                        )
                        .into_any_element()
                } else {
                    h_flex()
                        .gap_2()
                        .items_center()
                        .min_w_0()
                        .child(
                            div()
                                .text_base()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .truncate()
                                .child(thread_title),
                        )
                        .when_some(selected_project, |row, p| {
                            row.child(pill_badge(p.name.clone(), PillTone::Info, &palette, None))
                        })
                        .child(if is_archive {
                            pill_badge("아카이브 · 읽기 전용", PillTone::Warning, &palette, None)
                        } else {
                            pill_badge("메인 타임라인", PillTone::Primary, &palette, None)
                        })
                        .when(is_archive && !effective_agent.tool.is_empty(), |row| {
                            row.child(pill_badge(
                                model_summary.clone(),
                                PillTone::Neutral,
                                &palette,
                                None,
                            ))
                        })
                        .into_any_element()
                })
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .when(is_archive, |row| {
                            row.child(
                                Button::new("chat-back-to-main-btn")
                                    .primary()
                                    .small()
                                    .label("메인 타임라인으로")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.return_to_main_chat_timeline(window, cx);
                                    })),
                            )
                        })
                        .when(!is_archive, |row| {
                            row.child(
                                Button::new("chat-reset-session-btn")
                                    .secondary()
                                    .small()
                                    .loading(state.resetting)
                                    .disabled(!can_reset)
                                    .label("새 주제로 전환")
                                    .tooltip("현재 세션을 초기화하고 새 주제로 이어갑니다")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reset_active_chat_session(cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new("chat-memory-btn")
                                .secondary()
                                .small()
                                .disabled(state.selected_project_id.is_none())
                                .label("메모리")
                                .tooltip("프로젝트 상시 메모리 열람 및 편집")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_chat_memory_modal(window, cx);
                                })),
                        )
                        .child(
                            Button::new("chat-search-btn")
                                .secondary()
                                .small()
                                .icon(IconName::Search)
                                .disabled(state.selected_project_id.is_none())
                                .label("검색")
                                .tooltip("메인 타임라인 및 아카이브 통합 검색")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_chat_search_modal(window, cx);
                                })),
                        )
                        .child(
                            Button::new("chat-archive-btn")
                                .secondary()
                                .small()
                                .disabled(state.selected_project_id.is_none())
                                .label(archive_label)
                                .tooltip("이전 대화 아카이브 열람 (읽기 전용)")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_chat_archive_modal(cx);
                                })),
                        )
                        .child({
                            let btn = Button::new("chat-btw-header-btn")
                                .small()
                                .disabled(state.selected_project_id.is_none())
                                .label("/btw")
                                .tooltip("임시 사이드 패널 열기/닫기")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_btw_panel(window, cx);
                                }));
                            if state.btw.open {
                                btn.primary()
                            } else {
                                btn.secondary()
                            }
                        })
                        .when_some(
                            cid_for_rename.filter(|_| !is_renaming && is_archive),
                            |row, cid| {
                                let title_copy = current_title_for_rename.clone();
                                row.child(
                                    Button::new("chat-conv-rename-btn")
                                        .ghost()
                                        .small()
                                        .label("이름 변경")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.start_chat_rename(
                                                cid.clone(),
                                                title_copy.clone(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                            },
                        )
                        .when_some(
                            cid_for_delete.filter(|_| !is_confirming_delete && is_archive),
                            |row, cid| {
                                row.child(
                                    Button::new("chat-conv-delete-btn")
                                        .ghost()
                                        .small()
                                        .icon(IconName::Delete)
                                        .label("삭제")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.chat_state.confirm_delete_conversation_id =
                                                Some(cid.clone());
                                            cx.notify();
                                        })),
                                )
                            },
                        ),
                ),
        )
        .when(is_archive, |col| {
            col.child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .border_t_1()
                    .border_color(palette.warning.s200)
                    .bg(palette.warning.s50)
                    .px_6()
                    .py_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.warning.s800)
                            .child("이전 대화 아카이브를 읽기 전용으로 보고 있어요. 새 메시지는 프로젝트 메인 타임라인에서 보낼 수 있어요."),
                    )
                    .child(
                        Button::new("chat-archive-banner-back")
                            .secondary()
                            .small()
                            .label("메인 타임라인으로 돌아가기")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.return_to_main_chat_timeline(window, cx);
                            })),
                    ),
            )
        })
        .when_some(state.reset_notice.clone(), |col, notice| {
            col.child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .border_t_1()
                    .border_color(palette.info.s200)
                    .bg(palette.info.s50)
                    .px_6()
                    .py_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.info.s800)
                            .child(notice),
                    )
                    .child(
                        Button::new("chat-reset-notice-close")
                            .ghost()
                            .small()
                            .label("닫기")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.chat_state.reset_notice = None;
                                cx.notify();
                            })),
                    ),
            )
        })
        .when_some(
            multi_repo_picker,
            |col, (repos, active_repo, active_repo_path_ok)| {
                col.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .border_t_1()
                        .border_color(palette.border)
                        .bg(palette.background)
                        .px_6()
                        .py_2()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(palette.text_muted)
                                .child("대화할 레포"),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .flex_wrap()
                                .gap_1p5()
                                .children(repos.into_iter().enumerate().map(|(idx, repo)| {
                                    let repo_name = repo.name.clone();
                                    let is_selected =
                                        active_repo.as_deref() == Some(repo_name.as_str());
                                    let label = if repo.path_ok {
                                        repo_name.clone()
                                    } else {
                                        format!("{repo_name} (경로 없음)")
                                    };
                                    let btn = Button::new(("chat-new-repo-opt", idx))
                                        .small()
                                        .disabled(is_sending)
                                        .label(label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.select_new_chat_repo(repo_name.clone(), cx);
                                        }));
                                    if is_selected {
                                        btn.primary()
                                    } else {
                                        btn.secondary()
                                    }
                                })),
                        )
                        .when(!active_repo_path_ok, |row| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(palette.danger.s700)
                                    .child("선택한 레포의 작업 경로를 찾을 수 없어요."),
                            )
                        }),
                )
            },
        )
        .when(is_confirming_delete, |col| {
            let cid = cid_for_delete_confirm.clone().unwrap_or_default();
            col.child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .border_t_1()
                    .border_color(palette.danger.s200)
                    .bg(palette.danger.s50)
                    .px_6()
                    .py_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.danger.s800)
                            .child("이 대화를 삭제할까요? 메시지 기록이 함께 지워져요."),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Button::new("chat-delete-confirm")
                                    .danger()
                                    .loading(state.delete_busy)
                                    .disabled(state.delete_busy)
                                    .label("대화 삭제")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_chat_conversation(cid.clone(), cx);
                                    })),
                            )
                            .child(
                                Button::new("chat-delete-cancel")
                                    .secondary()
                                    .disabled(state.delete_busy)
                                    .label("취소")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.chat_state.confirm_delete_conversation_id = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
        });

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
                    .child("읽기 전용 아카이브 대화예요. 이어서 대화하려면 메인 타임라인으로 이동하세요."),
            )
            .child(
                Button::new("chat-archive-footer-back")
                    .primary()
                    .small()
                    .label("메인 타임라인으로 이동")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.return_to_main_chat_timeline(window, cx);
                    })),
            )
            .into_any_element()
    } else {
        composer.into_any_element()
    };

    v_flex()
        .id("chat-drop-zone")
        .group("chat-drop-zone")
        .flex_1()
        .h_full()
        .min_h_0()
        .min_w_0()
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
            this.handle_chat_dropped_paths(paths, cx);
        }))
        .child(header_bar)
        .child(timeline)
        .child(footer)
        .into_any_element()
}

pub fn can_accept_external_paths_drop(can_accept: bool, paths: &ExternalPaths) -> bool {
    can_accept && !paths.paths().is_empty()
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

#[allow(clippy::too_many_arguments)]
fn render_chat_message(
    msg_idx: usize,
    msg: &ChatMessage,
    is_last_message: bool,
    is_busy_or_sending: bool,
    state: &ChatViewState,
    web_url: Option<&str>,
    theme: &TpTheme,
    copied_code_block_key: Option<&str>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let alignment = chat_bubble_alignment(&msg.role);
    let is_user = alignment == ChatBubbleAlignment::End;
    let body_text = msg.text.as_deref().unwrap_or("");

    if alignment == ChatBubbleAlignment::Center && !msg.failed && msg.attachments.is_empty() {
        let is_reset = msg.role == "reset";
        let label = if body_text.trim().is_empty() {
            if is_reset {
                "새 주제로 전환했어요".to_string()
            } else {
                "대화를 압축하는 중이에요".to_string()
            }
        } else {
            body_text.to_string()
        };
        let time_suffix = format_relative_time(&msg.ts);
        let full_label = if is_reset && !time_suffix.is_empty() {
            format!("{label} · {time_suffix}")
        } else {
            label
        };
        return h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .py_2()
            .child(
                div().flex_1().h(px(1.0)).bg(if is_reset {
                    palette.primary_scale.s200
                } else {
                    palette.border
                }),
            )
            .child(
                div()
                    .px_2p5()
                    .py_0p5()
                    .rounded_full()
                    .when(is_reset, |d| {
                        d.bg(palette.primary_scale.s50)
                            .border_1()
                            .border_color(palette.primary_scale.s200)
                    })
                    .text_xs()
                    .text_color(if is_reset {
                        palette.primary
                    } else {
                        palette.text_muted
                    })
                    .child(full_label),
            )
            .child(
                div().flex_1().h(px(1.0)).bg(if is_reset {
                    palette.primary_scale.s200
                } else {
                    palette.border
                }),
            )
            .into_any_element();
    }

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
    let mut svg_inline_atts: Vec<&ChatAttachment> = Vec::new();
    let mut artifact_atts: Vec<&ChatAttachment> = Vec::new();
    for att in msg
        .attachments
        .iter()
        .filter(|a| !a.image && is_html_artifact_attachment(a))
    {
        if html_artifact_kind(att) == Some(HtmlArtifactKind::Svg)
            && resolve_svg_inline_display(state.cached_svg_previews.get(&att.url))
                != SvgInlineDisplay::FallbackCard
        {
            svg_inline_atts.push(att);
        } else {
            artifact_atts.push(att);
        }
    }
    let has_artifact_card = !artifact_atts.is_empty();
    let clarify_parsed = (msg.role == "assistant").then(|| parse_clarify_blocks(body_text));
    let markdown_source = clarify_parsed
        .as_ref()
        .map(|p| p.display_markdown.as_str())
        .unwrap_or(body_text);
    let has_clarify_card = clarify_parsed
        .as_ref()
        .is_some_and(|p| !p.blocks.is_empty());

    let is_assistant = msg.role == "assistant";
    let btw_enabled = state.selected_project_id.is_some();
    let msg_raw_md = body_text.to_string();
    let msg_ctx_spec = MessageContextMenuSpec {
        raw_markdown: body_text,
        allow_btw: is_assistant,
        btw_enabled,
    };

    let mut card = v_flex()
        .min_w_0()
        .max_w(relative(CHAT_BUBBLE_MAX_WIDTH_RATIO))
        .when(has_artifact_card || has_clarify_card, |c| c.w_full())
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
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                this.open_context_menu(
                    ev.position,
                    build_chat_message_menu_items(&msg_raw_md, None, is_assistant, btw_enabled),
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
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

    let conv_scope = state.selected_conversation_id.as_deref().unwrap_or("none");
    if !markdown_source.is_empty() {
        card = render_markdown_body(
            card,
            conv_scope,
            "chat-msg",
            msg_idx * 1000,
            markdown_source,
            msg_ctx_spec,
            web_url,
            theme,
            copied_code_block_key,
            cx,
        );
    }

    if let Some(parsed) = clarify_parsed
        && !parsed.blocks.is_empty()
    {
        let mode = resolve_project_clarify_mode(
            is_last_message,
            msg.failed,
            state.is_viewing_archive(),
            is_busy_or_sending,
            state.can_send(),
        );
        for (block_idx, block) in parsed.blocks.iter().enumerate() {
            let card_key = format!("project:{conv_scope}:{}:{block_idx}", msg.id);
            card = card.child(render_clarify_card(
                ClarifyTarget::ProjectChat,
                &card_key,
                block,
                mode,
                &state.clarify_ui,
                theme,
                cx,
            ));
        }
    }

    if !msg.attachments.is_empty() {
        let image_atts: Vec<&ChatAttachment> = msg.attachments.iter().filter(|a| a.image).collect();
        let other_atts: Vec<&ChatAttachment> = msg
            .attachments
            .iter()
            .filter(|a| !a.image && !is_html_artifact_attachment(a))
            .collect();

        // 1. Inline image thumbnails (click to expand in ImageViewerModal)
        if !image_atts.is_empty() {
            let mut img_row = h_flex().flex_wrap().items_start().gap_2().pt_1();
            for (img_idx, att) in image_atts.iter().enumerate() {
                let att_url = att.url.clone();
                let att_name = att.name.clone();
                let cached = state.cached_images.get(&att.url);
                let id_key = msg_idx * 1000 + img_idx;
                let tile: AnyElement = match cached {
                    Some(CachedAttachmentImage::Ready { image, .. }) => {
                        let open_url = att_url.clone();
                        let ctx_url = att_url.clone();
                        let ctx_name = att_name.clone();
                        v_flex()
                            .id(("chat-img-thumb", id_key))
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
                                        build_image_attachment_menu_items(
                                            &ctx_url, &ctx_name, true, false,
                                        ),
                                        window,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                }),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_chat_image_viewer(&open_url, cx);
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
                    Some(CachedAttachmentImage::Error(err)) => {
                        let ctx_url = att_url.clone();
                        let ctx_name = att_name.clone();
                        v_flex()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.danger.s200)
                            .bg(palette.danger.s50)
                            .p_2()
                            .gap_1()
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    this.open_context_menu(
                                        ev.position,
                                        build_image_attachment_menu_items(
                                            &ctx_url, &ctx_name, false, false,
                                        ),
                                        window,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(palette.danger.s700)
                                    .child(format!("{att_name}: {err}")),
                            )
                            .child(
                                Button::new(("chat-img-retry", id_key))
                                    .secondary()
                                    .label("다시 불러오기")
                                    .on_click(cx.listener({
                                        let att_ct = att.content_type.clone();
                                        move |this, _, _, cx| {
                                            this.fetch_chat_image_attachment(
                                                att_url.clone(),
                                                att_name.clone(),
                                                att_ct.clone(),
                                                cx,
                                            );
                                        }
                                    })),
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
                                        build_image_attachment_menu_items(
                                            &ctx_url, &ctx_name, false, false,
                                        ),
                                        window,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                }),
                            )
                            .child(format!("{att_name} 불러오는 중…"))
                            .into_any_element()
                    }
                };
                img_row = img_row.child(tile);
            }
            card = card.child(img_row);
        }

        // 1b. Inline rasterized SVG previews (click to open full artifact view; fallback -> card)
        if !svg_inline_atts.is_empty() {
            let mut svg_row = h_flex().flex_wrap().items_start().gap_2().pt_1();
            for (svg_idx, att) in svg_inline_atts.iter().enumerate() {
                let att_url = att.url.clone();
                let att_name = att.name.clone();
                let cached = state.cached_svg_previews.get(&att.url);
                let id_key = msg_idx * 1000 + svg_idx;
                let tile: AnyElement = match cached {
                    Some(CachedSvgPreview::Ready { image, .. }) => {
                        let open_url = att_url.clone();
                        let open_name = att_name.clone();
                        let open_size = att.size;
                        let ctx_url = att_url.clone();
                        let ctx_name = att_name.clone();
                        let is_preview_loading = state.is_artifact_preview_loading(&att.url, None);
                        v_flex()
                            .id(("chat-svg-thumb", id_key))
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
                                this.open_chat_artifact_full_view(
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
                                        if is_preview_loading { "여는 중…" } else { "SVG" },
                                        PillTone::Info,
                                        &palette,
                                        None,
                                    )),
                            )
                            .into_any_element()
                    }
                    _ => {
                        let ctx_url = att_url.clone();
                        let ctx_name = att_name.clone();
                        let open_size = att.size;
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
            card = card.child(svg_row);
        }

        // 2. HTML / SVG artifact cards
        for (art_idx, att) in artifact_atts.iter().enumerate() {
            if let Some(kind) = html_artifact_kind(att) {
                card = card.child(render_html_artifact_card(
                    msg_idx * 1000 + art_idx,
                    att,
                    kind,
                    state,
                    theme,
                    cx,
                ));
            }
        }

        // 3. Other file attachments with download action
        if !other_atts.is_empty() {
            let mut file_row = h_flex().flex_wrap().gap_1p5().pt_1();
            for (f_idx, att) in other_atts.iter().enumerate() {
                let dl_url = att.url.clone();
                let dl_name = att.name.clone();
                let ctx_url = att.url.clone();
                let ctx_name = att.name.clone();
                file_row = file_row.child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.background)
                        .px_2p5()
                        .py_1()
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                this.open_context_menu(
                                    ev.position,
                                    build_file_attachment_menu_items(&ctx_url, &ctx_name),
                                    window,
                                    cx,
                                );
                                cx.stop_propagation();
                            }),
                        )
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
                            Button::new(("chat-file-dl", msg_idx * 1000 + f_idx))
                                .ghost()
                                .small()
                                .label("다운로드")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.download_chat_attachment(
                                        dl_url.clone(),
                                        dl_name.clone(),
                                        cx,
                                    );
                                })),
                        ),
                );
            }
            card = card.child(file_row);
        }
    }

    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .map(|row| match alignment {
            ChatBubbleAlignment::End => row.justify_end(),
            ChatBubbleAlignment::Start => row.justify_start(),
            ChatBubbleAlignment::Center => row.justify_center(),
        })
        .child(card)
        .into_any_element()
}

fn render_html_artifact_card(
    id_key: usize,
    att: &ChatAttachment,
    kind: HtmlArtifactKind,
    state: &ChatViewState,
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
                            Button::new(("artifact-code-toggle", id_key))
                                .secondary()
                                .label(if expanded { "코드 숨기기" } else { "코드 보기" })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_chat_artifact_code(url_toggle.clone(), cx);
                                })),
                        )
                        .child(
                            Button::new(("artifact-download", id_key))
                                .secondary()
                                .label("다운로드")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.download_chat_attachment(
                                        url_dl.clone(),
                                        name_dl.clone(),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new(("artifact-open-browser", id_key))
                                .secondary()
                                .icon(IconName::ExternalLink)
                                .loading(is_browser_loading)
                                .label(if is_browser_loading {
                                    "여는 중…"
                                } else {
                                    "브라우저에서 열기"
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.preview_chat_artifact_in_browser(
                                        url_browser.clone(),
                                        name_browser.clone(),
                                        kind,
                                        att_size,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new(("artifact-preview", id_key))
                                .primary()
                                .loading(is_in_app_loading)
                                .label(if is_in_app_loading {
                                    "여는 중…"
                                } else {
                                    "미리보기"
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_chat_artifact_full_view(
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
                    .id(("artifact-code-body", id_key))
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
                    .p_3()
                    .text_xs()
                    .text_color(palette.danger.s700)
                    .child(format!("원본 코드를 불러오지 못했어요: {err}"))
                    .into_any_element(),
                _ => div()
                    .p_3()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child("원본 코드를 불러오는 중…")
                    .into_any_element(),
            };
            col.child(body)
        })
        .into_any_element()
}

pub fn render_image_viewer_modal(
    modal: &ImageViewerModal,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let total = modal.items.len();
    let idx = modal.index.min(total.saturating_sub(1));
    let Some(entry) = modal.items.get(idx) else {
        return div().into_any_element();
    };
    let dl_name = entry.name.clone();
    let dl_bytes = entry.bytes.clone();
    let ctx_url = entry.url.clone();
    let ctx_name = entry.name.clone();

    let card = v_flex()
        .id("chat-image-viewer-card")
        .w(rems(56.0))
        .max_w(px(960.0))
        .max_h(px(760.0))
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .shadow_xl()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(palette.border)
                .px_4()
                .py_2p5()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .truncate()
                                .child(entry.name.clone()),
                        )
                        .when(total > 1, |row| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(palette.text_muted)
                                    .child(format!("{} / {}", idx + 1, total)),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .when(total > 1, |row| {
                            row.child(
                                Button::new("img-viewer-prev")
                                    .secondary()
                                    .label("이전")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(v) = this.chat_state.image_viewer.as_mut()
                                            && !v.items.is_empty()
                                        {
                                            v.index = (v.index + v.items.len() - 1) % v.items.len();
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("img-viewer-next")
                                    .secondary()
                                    .label("다음")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(v) = this.chat_state.image_viewer.as_mut()
                                            && !v.items.is_empty()
                                        {
                                            v.index = (v.index + 1) % v.items.len();
                                            cx.notify();
                                        }
                                    })),
                            )
                        })
                        .child(
                            Button::new("img-viewer-download")
                                .secondary()
                                .label("다운로드")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.save_bytes_with_prompt(
                                        dl_name.clone(),
                                        dl_bytes.clone(),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("img-viewer-close")
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.chat_state.image_viewer = None;
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.background)
                .p_4()
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        this.open_context_menu(
                            ev.position,
                            build_image_attachment_menu_items(&ctx_url, &ctx_name, true, true),
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .child(
                    img(entry.image.clone())
                        .max_w(px(900.0))
                        .max_h(px(640.0))
                        .object_fit(ObjectFit::Contain),
                ),
        );

    div()
        .id("chat-image-viewer-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .bg(hsla(0.0, 0.0, 0.0, 0.65))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.chat_state.image_viewer = None;
                cx.notify();
            }),
        )
        .child(card)
        .into_any_element()
}

fn render_live_turn_bubble(
    live: &ChatLiveTurn,
    stopping: bool,
    conv_scope: &str,
    web_url: Option<&str>,
    theme: &TpTheme,
    copied_code_block_key: Option<&str>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let conn_tone = match live.connection {
        ChatStreamConnection::Live => PillTone::Success,
        ChatStreamConnection::Connecting | ChatStreamConnection::Reconnecting => PillTone::Info,
        ChatStreamConnection::Fallback => PillTone::Warning,
    };

    let live_raw_md = live.text.clone();
    let live_ctx_spec = MessageContextMenuSpec {
        raw_markdown: &live.text,
        allow_btw: false,
        btw_enabled: false,
    };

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
        let clarify_parsed = parse_clarify_blocks_with_streaming(&live.text, true);
        if !clarify_parsed.display_markdown.is_empty() {
            card = render_markdown_body(
                card,
                conv_scope,
                "chat-live",
                0,
                &clarify_parsed.display_markdown,
                live_ctx_spec,
                web_url,
                theme,
                copied_code_block_key,
                cx,
            );
        }
        if clarify_parsed.has_pending_block || !clarify_parsed.blocks.is_empty() {
            card = card.child(render_clarify_pending_card(theme));
        } else if clarify_parsed.display_markdown.is_empty() {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("응답을 생성하고 있어요…"),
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

#[derive(Clone, Copy)]
struct MessageContextMenuSpec<'a> {
    raw_markdown: &'a str,
    allow_btw: bool,
    btw_enabled: bool,
}

#[allow(clippy::too_many_arguments)]
fn render_markdown_body(
    mut container: gpui_kit::Div,
    scope: &str,
    id_prefix: &'static str,
    base_id: usize,
    source: &str,
    ctx_spec: MessageContextMenuSpec<'_>,
    web_url: Option<&str>,
    theme: &TpTheme,
    copied_code_block_key: Option<&str>,
    cx: &mut Context<DesktopShell>,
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
                        .min_w_0()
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
                let lang_label = language
                    .filter(|l| !l.trim().is_empty())
                    .unwrap_or_else(|| "code".to_string());
                let open_url = if is_html_artifact {
                    web_url.map(str::to_string)
                } else {
                    None
                };
                let html_id: gpui_kit::SharedString = format!("{id_prefix}-html").into();
                let copy_id: gpui_kit::SharedString = format!("{id_prefix}-copy").into();
                let scroll_id: gpui_kit::SharedString = format!("{id_prefix}-code").into();
                let text_id: gpui_kit::SharedString = format!("{id_prefix}-code-text").into();
                let copy_key = format!("{scope}:{id_prefix}-{elem_idx}");
                let is_copied = copied_code_block_key == Some(copy_key.as_str());
                let copy_text = code.clone();
                let ctx_copy_key = copy_key.clone();
                let ctx_code = code.clone();
                let ctx_raw_md = ctx_spec.raw_markdown.to_string();
                let ctx_allow_btw = ctx_spec.allow_btw;
                let ctx_btw_enabled = ctx_spec.btw_enabled;
                container = container.child(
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
                                            copy_key: Some(ctx_copy_key.clone()),
                                            code: ctx_code.clone(),
                                        }),
                                        ctx_allow_btw,
                                        ctx_btw_enabled,
                                    ),
                                    window,
                                    cx,
                                );
                                cx.stop_propagation();
                            }),
                        )
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .px_3p5()
                                .py_1p5()
                                .border_b_1()
                                .border_color(palette.border)
                                .bg(palette.grey.s50)
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(theme.typography.mono_family.clone())
                                        .text_size(text_secondary_size())
                                        .font_semibold()
                                        .text_color(palette.text_muted)
                                        .child(lang_label),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_shrink_0()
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
                                        })
                                        .child(
                                            Button::new((copy_id, elem_idx))
                                                .ghost()
                                                .small()
                                                .icon(if is_copied {
                                                    IconName::Check
                                                } else {
                                                    IconName::Copy
                                                })
                                                .label(if is_copied { "복사됨" } else { "복사" })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.copy_code_block(
                                                        copy_key.clone(),
                                                        copy_text.clone(),
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id((scroll_id, elem_idx))
                                .p_3p5()
                                .overflow_x_scrollbar()
                                .child(selectable_code_block(
                                    (text_id, elem_idx),
                                    &code,
                                    theme,
                                    text_secondary_size(),
                                )),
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
        let key = ChatDraftKey::conversation("prof-1", "proj-a", "conv-42");
        state.active_draft_key = Some(key.clone());
        state.drafts.mark_sending(key);
        assert!(state.is_active_sending());
        assert_eq!(state.current_web_hash(), "#projects/proj-a/chat/conv-42");

        state.selected_conversation_id = None;
        assert_eq!(state.current_web_hash(), "#projects/proj-a/chat");

        state.reset_for_profile_switch();
        assert_eq!(state.current_web_hash(), "#projects");
        assert!(state.loaded_profile_id.is_none());
        assert!(!state.is_active_sending());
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
    fn can_send_blocks_during_streaming_sending_and_invalid_new_repo() {
        use tp_core::ProjectRepo;

        let mut state = ChatViewState::default();
        assert!(!state.can_send());

        state.selected_project_id = Some("proj-a".to_string());
        let key_a = ChatDraftKey::conversation("prof-1", "proj-a", "conv-1");
        state.selected_conversation_id = Some("conv-1".to_string());
        state.active_draft_key = Some(key_a.clone());
        assert!(state.can_send());

        state.live_turn = Some(ChatLiveTurn::default());
        assert!(!state.can_send());

        state.live_turn = None;
        state.drafts.mark_sending(key_a.clone());
        assert!(!state.can_send());

        // Switching to another conversation while conv-1 is sending does NOT block conv-2.
        let key_b = ChatDraftKey::conversation("prof-1", "proj-a", "conv-2");
        state.selected_conversation_id = Some("conv-2".to_string());
        state.active_draft_key = Some(key_b);
        assert!(state.can_send());

        // In unsorted multi-repo NewDraft mode, selecting a repo with path_ok=false blocks sending.
        state.projects = vec![Project {
            id: "unsorted".to_string(),
            name: "미분류".to_string(),
            unsorted: true,
            repo: Some("repo-ok".to_string()),
            path_ok: true,
            repos: vec![
                ProjectRepo {
                    name: "repo-ok".to_string(),
                    path_ok: true,
                    ..ProjectRepo::default()
                },
                ProjectRepo {
                    name: "repo-missing".to_string(),
                    path_ok: false,
                    ..ProjectRepo::default()
                },
            ],
            ..Project::default()
        }];
        state.selected_project_id = Some("unsorted".to_string());
        state.selected_conversation_id = None;
        let key_new = ChatDraftKey::new_draft("prof-1", "unsorted");
        state.active_draft_key = Some(key_new.clone());
        assert!(state.can_send());
        assert_eq!(state.active_new_draft_repo().as_deref(), Some("repo-ok"));

        state
            .drafts
            .set_selected_repo(key_new, Some("repo-missing".to_string()));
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

    #[test]
    fn clear_transient_ui_resets_modals_and_conversation_actions() {
        let mut state = ChatViewState::default();
        state.renaming_conversation_id = Some("conv-1".to_string());
        state.rename_busy = true;
        state.confirm_delete_conversation_id = Some("conv-1".to_string());
        state.delete_busy = true;
        state.image_viewer = Some(ImageViewerModal {
            items: Vec::new(),
            index: 0,
        });
        state.attachment_notice = Some("notice".to_string());
        state.expanded_artifact_code.insert("art-1".to_string());
        state.clear_transient_ui();

        assert!(state.renaming_conversation_id.is_none());
        assert!(!state.rename_busy);
        assert!(state.confirm_delete_conversation_id.is_none());
        assert!(!state.delete_busy);
        assert!(state.image_viewer.is_none());
        assert!(state.attachment_notice.is_none());
        assert!(state.expanded_artifact_code.is_empty());
    }

    #[test]
    fn chat_view_state_scroll_actions_update_handle_and_reset_on_profile_switch() {
        let mut state = ChatViewState::default();
        let select_action = state.scroll_tracker.on_conversation_selected("conv-long");
        assert_eq!(select_action, ChatScrollAction::ResetToTop);
        state.apply_timeline_scroll_action(select_action);

        let load_action = state
            .scroll_tracker
            .on_thread_loaded("conv-long", 25, false, 0.0, 0.0);
        assert_eq!(load_action, ChatScrollAction::ScrollToBottom);
        state.apply_timeline_scroll_action(load_action);
        assert!(state.scroll_tracker.take_pending_scroll_to_bottom());

        // Simulate scrolled-up reading position
        state
            .timeline_scroll_handle
            .set_offset(point(px(0.0), px(-400.0)));
        assert_eq!(state.timeline_scroll_metrics().0, -400.0);
        assert_eq!(
            state.scroll_tracker.on_stream_update(-400.0, 5_000.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!state.scroll_tracker.is_pinned_to_bottom());

        // Re-entering chat with a loaded thread re-pins and arms bottom scroll.
        let reentry_action = state.scroll_tracker.on_chat_entered(true);
        assert_eq!(reentry_action, ChatScrollAction::ScrollToBottom);
        state.apply_timeline_scroll_action(reentry_action);
        assert!(state.scroll_tracker.take_pending_scroll_to_bottom());
        assert_eq!(
            state.scroll_tracker.on_layout_metrics(-5_000.0, 5_000.0),
            ChatScrollAction::KeepPosition
        );
        // Async layout growth after initial bottom scroll re-arms ScrollToBottom.
        assert_eq!(
            state.scroll_tracker.on_layout_metrics(-5_000.0, 6_400.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(state.scroll_tracker.take_pending_scroll_to_bottom());

        // Profile switch resets both scroll tracker and scroll handle offset to top.
        state.conversation_search_query = "release".to_string();
        state.reset_for_profile_switch();
        assert!(state.conversation_search_query.is_empty());
        assert!(state.scroll_tracker.is_pinned_to_bottom());
        assert!(!state.scroll_tracker.has_pending_scroll_to_bottom());
        assert_eq!(state.timeline_scroll_metrics().0, 0.0);
    }

    #[test]
    fn chat_view_state_isolates_drafts_across_conversations_and_profile_switches() {
        let mut state = ChatViewState::default();
        let key_a = ChatDraftKey::conversation("prof-1", "proj-a", "conv-a");
        let key_b = ChatDraftKey::conversation("prof-1", "proj-a", "conv-b");
        let key_prof2_a = ChatDraftKey::conversation("prof-2", "proj-a", "conv-a");

        // Enter conv-a and prepare text + image attachment
        assert_eq!(
            state.switch_active_draft(Some(key_a.clone()), ""),
            Some(String::new())
        );
        state.composer_sync.clear_pending();
        let img_draft = DraftAttachment {
            name: "shot.png".to_string(),
            content_type: "image/png".to_string(),
            bytes: vec![1, 2, 3, 4],
            is_image: true,
        };
        state.draft_attachments.push(img_draft.clone());
        state.draft_images = build_draft_images(&state.draft_attachments);
        state
            .drafts
            .set_attachments(key_a.clone(), state.draft_attachments.clone());

        // Switch to conv-b -> conv-a text & attachments saved; conv-b starts clean
        assert_eq!(
            state.switch_active_draft(Some(key_b.clone()), "unsent in A"),
            Some(String::new())
        );
        state.composer_sync.clear_pending();
        assert!(state.draft_attachments.is_empty());
        assert!(state.draft_images.is_empty());

        // Delayed send for conv-a completes while conv-b is active with its own draft
        state.drafts.mark_sending(key_a.clone());
        state.drafts.set_text(key_b.clone(), "draft in B".to_string());
        assert!(!state.drafts.complete_send(
            &key_a,
            state.active_draft_key.as_ref(),
            true
        ));
        assert_eq!(state.active_draft_text(), "draft in B");
        assert!(state.drafts.get(&key_a).is_none());

        // Switch profiles: active view resets, prof-1's conv-b draft stays stored, prof-2 is clean
        state
            .drafts
            .save_composer(key_b.clone(), "draft in B".to_string(), Vec::new());
        state.reset_for_profile_switch();
        assert!(state.active_draft_key.is_none());
        assert!(state.draft_attachments.is_empty());
        assert!(state.draft_images.is_empty());

        assert_eq!(
            state.switch_active_draft(Some(key_prof2_a), ""),
            Some(String::new())
        );
        assert!(state.draft_attachments.is_empty());

        // Switch back to prof-1 conv-b -> draft restored
        assert_eq!(
            state.switch_active_draft(Some(key_b), ""),
            Some("draft in B".to_string())
        );
    }

    #[test]
    fn new_draft_mode_survives_background_conversations_refresh() {
        let mut state = ChatViewState::default();
        state.selected_project_id = Some("proj-a".to_string());
        state.selected_conversation_id = None;
        state.new_draft_mode = true;

        let req = state.begin_conversations_load(None);
        let action = state.resolve_conversations_loaded(
            Some("prof-1"),
            "prof-1",
            "proj-a",
            req,
            true,
            Ok(vec![
                make_conversation("conv-1", "proj-a"),
                make_conversation("conv-2", "proj-a"),
            ]),
        );
        assert_eq!(action, ConversationsLoadedAction::None);
        assert!(state.selected_conversation_id.is_none());
        assert!(state.new_draft_mode);
        assert_eq!(state.conversations.len(), 2);
    }

    #[test]
    fn resolve_svg_inline_display_maps_states_and_clears_on_profile_switch() {
        assert_eq!(
            resolve_svg_inline_display(None),
            SvgInlineDisplay::FallbackCard
        );
        assert_eq!(
            resolve_svg_inline_display(Some(&CachedSvgPreview::Loading)),
            SvgInlineDisplay::Loading
        );
        assert_eq!(
            resolve_svg_inline_display(Some(&CachedSvgPreview::Fallback("bad svg".to_string()))),
            SvgInlineDisplay::FallbackCard
        );
        let ready = CachedSvgPreview::Ready {
            image: Arc::new(Image::from_bytes(
                ImageFormat::Png,
                vec![0x89, b'P', b'N', b'G'],
            )),
            width: 100,
            height: 80,
        };
        assert_eq!(
            resolve_svg_inline_display(Some(&ready)),
            SvgInlineDisplay::InlinePreview
        );

        let mut state = ChatViewState::default();
        state
            .cached_svg_previews
            .insert("/api/chat/file?name=a.svg".to_string(), ready);
        assert_eq!(state.cached_svg_previews.len(), 1);
        state.reset_for_profile_switch();
        assert!(state.cached_svg_previews.is_empty());
    }

    #[test]
    fn single_main_timeline_archive_readonly_and_reset_guards() {
        let mut state = ChatViewState::default();
        state.selected_project_id = Some("proj-a".to_string());

        let mut main_conv = make_conversation("conv-main", "proj-a");
        main_conv.is_main = true;
        let archive_conv = make_conversation("conv-old", "proj-a");

        // Conversations load prefers is_main even when archive appears first
        let req = state.begin_conversations_load(None);
        let action = state.resolve_conversations_loaded(
            Some("prof-1"),
            "prof-1",
            "proj-a",
            req,
            true,
            Ok(vec![archive_conv.clone(), main_conv.clone()]),
        );
        assert_eq!(
            action,
            ConversationsLoadedAction::SelectConversation("conv-main".to_string())
        );
        assert_eq!(state.main_conversation_id.as_deref(), Some("conv-main"));
        assert_eq!(state.archived_count(), 1);

        // Main timeline allows sending & resetting
        state.selected_conversation_id = Some("conv-main".to_string());
        assert!(!state.is_viewing_archive());
        assert!(state.can_send());
        assert!(state.can_reset());

        // Switching to an archive blocks sending & resetting (read-only)
        state.selected_conversation_id = Some("conv-old".to_string());
        assert!(state.is_viewing_archive());
        assert!(!state.can_send());
        assert!(!state.can_reset());
    }

    #[test]
    fn memory_modal_limit_and_btw_isolation_on_profile_switch() {
        let mut state = ChatViewState::default();
        assert_eq!(
            state.memory_modal.effective_max_length(),
            PROJECT_MEMORY_MAX_CHARS
        );
        state.memory_modal.open = true;
        state.memory_modal.project_id = Some("proj-a".to_string());
        state.memory_modal.content = "a".repeat(PROJECT_MEMORY_MAX_CHARS);
        assert!(!state.memory_modal.is_over_limit());
        state.memory_modal.content.push('b');
        assert!(state.memory_modal.is_over_limit());

        // /btw can send independently even while main timeline is streaming
        state.selected_project_id = Some("proj-a".to_string());
        state.live_turn = Some(ChatLiveTurn::default());
        assert!(!state.can_send());
        state.btw.open = true;
        state.btw.project_id = Some("proj-a".to_string());
        state.btw.thread_id = Some("btw-1".to_string());
        assert!(state.btw.can_send());

        // Profile switch isolates & clears /btw, memory modal, search modal, archive modal
        state.search_modal.open = true;
        state.archive_modal_open = true;
        state.reset_for_profile_switch();
        assert!(!state.btw.open);
        assert!(state.btw.thread_id.is_none());
        assert!(state.btw.project_id.is_none());
        assert!(!state.memory_modal.open);
        assert!(!state.memory_modal.loaded);
        assert!(!state.search_modal.open);
        assert!(!state.archive_modal_open);
        assert!(state.main_conversation_id.is_none());
    }

    #[test]
    fn memory_modal_blocks_save_when_load_fails_and_allows_after_load() {
        let mut mem = MemoryModalState {
            open: true,
            project_id: Some("proj-a".to_string()),
            loading: true,
            loaded: false,
            ..Default::default()
        };
        assert!(!mem.load_failed());
        assert!(!mem.can_save());

        // Simulated ChatMemoryLoaded(Err(...)): loading ends, loaded stays false -> save blocked
        mem.loading = false;
        mem.error = Some("network timeout".to_string());
        assert!(mem.load_failed());
        assert!(!mem.can_save());

        // Retry succeeds: loaded becomes true -> save enabled
        mem.loading = false;
        mem.loaded = true;
        mem.error = None;
        mem.content = "existing memory".to_string();
        assert!(!mem.load_failed());
        assert!(mem.can_save());

        // Over limit or saving still blocks save
        mem.content = "x".repeat(PROJECT_MEMORY_MAX_CHARS + 1);
        assert!(!mem.can_save());
        mem.content = "ok".to_string();
        mem.saving = true;
        assert!(!mem.can_save());

        // Reset clears loaded state
        mem.reset();
        assert!(!mem.loaded);
        assert!(!mem.can_save());
    }

    #[test]
    fn main_composer_btw_rejects_when_busy_for_same_project() {
        let mut state = ChatViewState::default();
        assert_eq!(
            state.plan_main_composer_btw("질문"),
            MainComposerBtwAction::Ignore
        );

        state.selected_project_id = Some("proj-a".to_string());
        assert_eq!(
            state.plan_main_composer_btw(""),
            MainComposerBtwAction::OpenOnly
        );
        assert_eq!(
            state.plan_main_composer_btw("질문"),
            MainComposerBtwAction::OpenAndSend("질문".to_string())
        );

        // Busy sending on same project -> RejectBusy (preserve user's main composer input)
        state.btw.open = true;
        state.btw.project_id = Some("proj-a".to_string());
        state.btw.sending = true;
        assert_eq!(
            state.plan_main_composer_btw("새 질문"),
            MainComposerBtwAction::RejectBusy
        );
        // Bare `/btw` still opens panel
        assert_eq!(
            state.plan_main_composer_btw(""),
            MainComposerBtwAction::OpenOnly
        );

        // Busy streaming live_turn on same project -> RejectBusy
        state.btw.sending = false;
        state.btw.live_turn = Some(ChatLiveTurn::default());
        assert_eq!(
            state.plan_main_composer_btw("스트리밍 중 질문"),
            MainComposerBtwAction::RejectBusy
        );

        // Busy on a different project -> OpenAndSend (open_btw_panel resets btw for proj-a)
        state.btw.project_id = Some("proj-other".to_string());
        assert_eq!(
            state.plan_main_composer_btw("다른 프로젝트 질문"),
            MainComposerBtwAction::OpenAndSend("다른 프로젝트 질문".to_string())
        );
    }

    #[test]
    fn empty_conversations_response_does_not_clear_loaded_main_timeline() {
        let mut state = ChatViewState::default();
        state.selected_project_id = Some("proj-a".to_string());

        // Start conversations load, then GET /api/chat/main wins the race first
        let req = state.begin_conversations_load(None);
        let mut main_conv = make_conversation("conv-main", "proj-a");
        main_conv.is_main = true;
        state.main_conversation_id = Some("conv-main".to_string());
        state.selected_conversation_id = Some("conv-main".to_string());
        state.thread = Some(tp_core::ChatMessagesResponse {
            conversation: main_conv,
            messages: Vec::new(),
            busy: None,
            ..tp_core::ChatMessagesResponse::default()
        });

        // Stale GET /api/chat/conversations returns [] after main conversation was created
        let action = state.resolve_conversations_loaded(
            Some("prof-1"),
            "prof-1",
            "proj-a",
            req,
            true,
            Ok(Vec::new()),
        );
        assert_eq!(action, ConversationsLoadedAction::None);
        assert_eq!(state.main_conversation_id.as_deref(), Some("conv-main"));
        assert_eq!(state.selected_conversation_id.as_deref(), Some("conv-main"));
        assert!(state.thread.is_some());

        // Without a known main_conversation_id, empty list still clears cleanly
        state.main_conversation_id = None;
        let req2 = state.begin_conversations_load(None);
        let action2 = state.resolve_conversations_loaded(
            Some("prof-1"),
            "prof-1",
            "proj-a",
            req2,
            true,
            Ok(Vec::new()),
        );
        assert_eq!(action2, ConversationsLoadedAction::ClearConversation);
        assert!(state.selected_conversation_id.is_none());
        assert!(state.thread.is_none());
    }

    #[test]
    fn artifact_preview_request_guard_rejects_stale_profile_conversation_and_superseded_requests() {
        let mut state = ChatViewState::default();
        state.selected_conversation_id = Some("conv-1".to_string());

        let seq1 = state.begin_artifact_preview_request(
            "/api/chat/file?id=1",
            ArtifactPreviewLoadingTarget::InAppWebView,
        );
        assert!(state.is_artifact_preview_loading(
            "/api/chat/file?id=1",
            Some(ArtifactPreviewLoadingTarget::InAppWebView),
        ));
        assert!(!state.is_artifact_preview_loading(
            "/api/chat/file?id=1",
            Some(ArtifactPreviewLoadingTarget::ExternalBrowser),
        ));
        assert!(state.is_artifact_preview_request_current(
            Some("prof-1"),
            "prof-1",
            Some("conv-1"),
            seq1,
        ));

        // Wrong profile must be rejected
        assert!(!state.is_artifact_preview_request_current(
            Some("prof-2"),
            "prof-1",
            Some("conv-1"),
            seq1,
        ));
        assert!(!state.is_artifact_preview_request_current(None, "prof-1", Some("conv-1"), seq1));

        // Wrong conversation must be rejected
        assert!(!state.is_artifact_preview_request_current(
            Some("prof-1"),
            "prof-1",
            Some("conv-2"),
            seq1,
        ));

        // Starting a newer request supersedes seq1
        let seq2 = state.begin_artifact_preview_request(
            "/api/chat/file?id=2",
            ArtifactPreviewLoadingTarget::ExternalBrowser,
        );
        assert_ne!(seq1, seq2);
        assert!(!state.is_artifact_preview_request_current(
            Some("prof-1"),
            "prof-1",
            Some("conv-1"),
            seq1,
        ));
        assert!(state.is_artifact_preview_request_current(
            Some("prof-1"),
            "prof-1",
            Some("conv-1"),
            seq2,
        ));

        // Finishing stale seq1 must not clear seq2's loading state
        state.finish_artifact_preview_request(seq1);
        assert!(state.is_artifact_preview_loading(
            "/api/chat/file?id=2",
            Some(ArtifactPreviewLoadingTarget::ExternalBrowser),
        ));
        assert!(!state.is_artifact_preview_loading(
            "/api/chat/file?id=2",
            Some(ArtifactPreviewLoadingTarget::InAppWebView),
        ));

        // Conversation switch (`clear_transient_ui`) invalidates seq2 and clears loading state
        state.clear_transient_ui();
        assert!(!state.artifact_preview.is_in_flight());
        assert!(!state.is_artifact_preview_request_current(
            Some("prof-1"),
            "prof-1",
            Some("conv-1"),
            seq2,
        ));

        // Profile switch (`reset_for_profile_switch`) invalidates active request and clears loading state
        state.selected_conversation_id = Some("conv-1".to_string());
        let seq3 = state.begin_artifact_preview_request(
            "/api/chat/file?id=3",
            ArtifactPreviewLoadingTarget::InAppWebView,
        );
        state.reset_for_profile_switch();
        assert!(!state.artifact_preview.is_in_flight());
        assert!(!state.is_artifact_preview_request_current(
            Some("prof-1"),
            "prof-1",
            Some("conv-1"),
            seq3,
        ));
    }

    #[test]
    fn file_drop_gate_follows_sendability_and_modal_state() {
        let mut state = ChatViewState::default();
        // No project selected -> cannot accept file drops
        assert!(!state.can_accept_file_drop());

        state.selected_project_id = Some("proj-1".to_string());
        state.selected_conversation_id = Some("main-1".to_string());
        state.main_conversation_id = Some("main-1".to_string());
        assert!(state.can_accept_file_drop());

        // Archive view -> read-only, cannot accept drops
        state.selected_conversation_id = Some("arch-1".to_string());
        assert!(!state.can_accept_file_drop());
        state.selected_conversation_id = Some("main-1".to_string());
        assert!(state.can_accept_file_drop());

        // Modal overlays block drops over the chat panel
        state.memory_modal.open = true;
        assert!(!state.can_accept_file_drop());
        state.memory_modal.open = false;

        state.search_modal.open = true;
        assert!(!state.can_accept_file_drop());
        state.search_modal.open = false;

        state.archive_modal_open = true;
        assert!(!state.can_accept_file_drop());
        state.archive_modal_open = false;

        state.image_viewer = Some(ImageViewerModal {
            items: Vec::new(),
            index: 0,
        });
        assert!(!state.can_accept_file_drop());
        state.image_viewer = None;

        // Streaming turn blocks drops
        state.live_turn = Some(ChatLiveTurn::default());
        assert!(!state.can_accept_file_drop());
        state.live_turn = None;
        assert!(state.can_accept_file_drop());

        // ExternalPaths helper requires both can_accept and at least one path
        let empty_paths = ExternalPaths::default();
        let non_empty_paths = ExternalPaths(
            [std::path::PathBuf::from("/tmp/example.png")]
                .into_iter()
                .collect(),
        );
        assert!(!can_accept_external_paths_drop(true, &empty_paths));
        assert!(!can_accept_external_paths_drop(false, &non_empty_paths));
        assert!(can_accept_external_paths_drop(true, &non_empty_paths));
    }

    #[test]
    fn chat_agent_resolution_for_new_draft_and_existing_conversation() {
        let mut global = GlobalConf {
            agent: "codex".to_string(),
            ..GlobalConf::default()
        };
        global.agents.insert(
            "chat".to_string(),
            AgentConf {
                tool: Some("claude".to_string()),
                model: Some("sonnet".to_string()),
                effort: Some("medium".to_string()),
                ultracode: None,
                ..AgentConf::default()
            },
        );

        let mut state = ChatViewState::default();
        state.selected_project_id = Some("proj-1".to_string());
        let draft_key = ChatDraftKey::new_draft("prof-1", "proj-1");
        state.active_draft_key = Some(draft_key.clone());

        // New draft with no override defaults to global.agents.chat
        assert_eq!(state.active_agent_override(), None);
        let eff = state.effective_chat_agent(Some(&global));
        assert_eq!(eff.tool, "claude");
        assert_eq!(eff.model.as_deref(), Some("sonnet"));
        assert_eq!(eff.effort.as_deref(), Some("medium"));

        // Overriding new draft updates active_new_draft_agent and effective_chat_agent
        let draft_override = AgentConf {
            tool: Some("codex".to_string()),
            model: Some("gpt-5.4".to_string()),
            effort: Some("high".to_string()),
            ultracode: None,
            ..AgentConf::default()
        };
        state
            .drafts
            .set_selected_agent(draft_key, Some(draft_override.clone()));
        assert_eq!(state.active_new_draft_agent(), Some(draft_override.clone()));
        let eff_draft = state.effective_chat_agent(Some(&global));
        assert_eq!(eff_draft.tool, "codex");
        assert_eq!(eff_draft.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(eff_draft.effort.as_deref(), Some("high"));

        // Existing conversation without override follows global.agents.chat
        let conv = Conversation {
            id: "c-main".to_string(),
            is_main: true,
            ..Conversation::default()
        };
        state.selected_conversation_id = Some("c-main".to_string());
        state.conversations = vec![conv.clone()];
        state.thread = Some(ChatMessagesResponse {
            conversation: conv,
            messages: Vec::new(),
            busy: None,
            ..ChatMessagesResponse::default()
        });
        assert_eq!(state.active_agent_override(), None);
        assert_eq!(state.effective_chat_agent(Some(&global)).tool, "claude");

        // Applying an agent update updates both thread and conversations list
        let updated = Conversation {
            id: "c-main".to_string(),
            is_main: true,
            agent: Some(AgentConf {
                tool: Some("agy".to_string()),
                model: Some("neon".to_string()),
                effort: Some("high".to_string()),
                ultracode: None,
                ..AgentConf::default()
            }),
            effective_agent: Some(ChatEffectiveAgent {
                tool: "agy".to_string(),
                model: Some("neon".to_string()),
                effort: Some("high".to_string()),
                ultracode: false,
            }),
            ..Conversation::default()
        };
        state.apply_conversation_agent_updated(&updated);
        assert_eq!(
            state.effective_chat_agent(Some(&global)).summary_label(),
            "agy · neon · high"
        );
        assert_eq!(
            state.conversations[0]
                .agent
                .as_ref()
                .and_then(|a| a.tool.as_deref()),
            Some("agy")
        );
    }

    #[test]
    fn chat_agent_change_is_blocked_during_streaming_sending_reset_or_archive() {
        let mut state = ChatViewState::default();
        assert!(!state.can_change_agent());

        // Project selected, but neither main conversation nor new_draft_mode is ready yet -> blocked
        state.selected_project_id = Some("proj-1".to_string());
        assert!(!state.can_change_agent());
        state.new_draft_mode = true;
        assert!(state.can_change_agent());
        state.new_draft_mode = false;

        let main_conv = Conversation {
            id: "c-main".to_string(),
            is_main: true,
            ..Conversation::default()
        };
        state.selected_conversation_id = Some("c-main".to_string());
        state.main_conversation_id = Some("c-main".to_string());
        state.thread = Some(ChatMessagesResponse {
            conversation: main_conv,
            messages: Vec::new(),
            busy: None,
            ..ChatMessagesResponse::default()
        });
        assert!(state.can_change_agent());

        // Streaming (live_turn active) -> blocked
        state.live_turn = Some(ChatLiveTurn::default());
        assert!(!state.can_change_agent());
        state.live_turn = None;
        assert!(state.can_change_agent());

        // Thread busy snapshot -> blocked
        state.thread.as_mut().unwrap().busy = Some(tp_core::ChatBusyProgress::default());
        assert!(!state.can_change_agent());
        state.thread.as_mut().unwrap().busy = None;
        assert!(state.can_change_agent());

        // In-flight send -> blocked
        let key = ChatDraftKey::conversation("prof-1", "proj-1", "c-main");
        state.active_draft_key = Some(key.clone());
        state.drafts.mark_sending(key.clone());
        assert!(!state.can_change_agent());
        state.drafts.complete_send(&key, Some(&key), true);
        assert!(state.can_change_agent());

        // Resetting or agent update in flight -> blocked (and blocks send/reset too)
        state.resetting = true;
        assert!(!state.can_change_agent());
        state.resetting = false;
        state.agent_updating = true;
        assert!(!state.can_change_agent());
        assert!(!state.can_send());
        assert!(!state.can_reset());
        state.agent_updating = false;
        assert!(state.can_change_agent());
        assert!(state.can_send());
        assert!(state.can_reset());

        // Archive conversation (read-only) -> blocked
        state.thread.as_mut().unwrap().conversation.is_main = false;
        assert!(!state.can_change_agent());
    }

    #[test]
    fn failed_new_draft_send_preserves_composer_text_and_moves_to_created_conversation() {
        let mut state = ChatViewState::default();
        let draft_key = ChatDraftKey::new_draft("prof-1", "proj-1");
        let created_key = ChatDraftKey::conversation("prof-1", "proj-1", "c-new");
        let img = DraftAttachment {
            name: "err.png".to_string(),
            content_type: "image/png".to_string(),
            bytes: vec![9, 8, 7],
            is_image: true,
        };

        state.active_draft_key = Some(draft_key.clone());
        state
            .drafts
            .save_composer(draft_key.clone(), "preserve me".to_string(), vec![img.clone()]);
        state.drafts.mark_sending(draft_key.clone());

        // Sending failed: composer must NOT be cleared and draft stays intact.
        assert!(!state.drafts.complete_send(&draft_key, Some(&draft_key), false));
        assert_eq!(
            state.drafts.get(&draft_key).map(|d| d.text.as_str()),
            Some("preserve me")
        );
        assert_eq!(
            state.drafts.get(&draft_key).map(|d| d.attachments.len()),
            Some(1)
        );

        // When conversation creation succeeded before send failed, move draft to created_key.
        state.drafts.move_composer_draft(&draft_key, created_key.clone());
        assert!(state.drafts.get(&draft_key).is_none());
        assert_eq!(
            state.drafts.get(&created_key).map(|d| d.text.as_str()),
            Some("preserve me")
        );
        assert_eq!(
            state.drafts.get(&created_key).map(|d| d.attachments.len()),
            Some(1)
        );
    }

    #[test]
    fn clarify_send_preserves_composer_draft_and_resets_clarify_ui_on_profile_switch() {
        let mut state = ChatViewState::default();
        let key = ChatDraftKey::conversation("prof-1", "proj-1", "c-1");
        state.active_draft_key = Some(key.clone());
        state
            .drafts
            .save_composer(key.clone(), "keep draft".to_string(), Vec::new());

        state.drafts.mark_sending(key.clone());
        assert!(state.is_active_sending());
        state.drafts.finish_sending(&key);
        assert!(!state.is_active_sending());
        assert_eq!(
            state.drafts.get(&key).map(|d| d.text.as_str()),
            Some("keep draft")
        );

        state.clarify_ui.toggle_expanded_inactive("project:c-1:10:0");
        assert!(state.clarify_ui.is_expanded_inactive("project:c-1:10:0"));
        state.reset_for_profile_switch();
        assert!(!state.clarify_ui.is_expanded_inactive("project:c-1:10:0"));
    }

    #[test]
    fn project_is_active_clarify_card_key_rejects_stale_cross_conv_busy_and_archive() {
        let mut state = ChatViewState::default();
        state.selected_project_id = Some("proj-1".to_string());
        state.selected_conversation_id = Some("c-1".to_string());
        state.main_conversation_id = Some("c-1".to_string());
        state.thread = Some(ChatMessagesResponse {
            conversation: Conversation {
                id: "c-1".to_string(),
                is_main: true,
                ..Conversation::default()
            },
            messages: vec![
                ChatMessage {
                    id: 1,
                    role: "user".to_string(),
                    text: Some("hi".to_string()),
                    ..ChatMessage::default()
                },
                ChatMessage {
                    id: 2,
                    role: "assistant".to_string(),
                    text: Some("```clarify\n{}\n```".to_string()),
                    ..ChatMessage::default()
                },
            ],
            busy: None,
            ..ChatMessagesResponse::default()
        });

        assert!(state.is_active_clarify_card_key("project:c-1:2:0"));
        assert!(!state.is_active_clarify_card_key("project:c-1:1:0"));
        assert!(!state.is_active_clarify_card_key("project:c-other:2:0"));

        // Busy or stopping -> rejected
        state.stopping = true;
        assert!(!state.is_active_clarify_card_key("project:c-1:2:0"));
        state.stopping = false;
        state.thread.as_mut().unwrap().busy = Some(tp_core::ChatBusyProgress::default());
        assert!(!state.is_active_clarify_card_key("project:c-1:2:0"));
        state.thread.as_mut().unwrap().busy = None;

        // Archive -> rejected
        state.thread.as_mut().unwrap().conversation.is_main = false;
        assert!(!state.is_active_clarify_card_key("project:c-1:2:0"));
        state.thread.as_mut().unwrap().conversation.is_main = true;

        // User reply appended -> previous assistant card rejected
        state.thread.as_mut().unwrap().messages.push(ChatMessage {
            id: 3,
            role: "user".to_string(),
            text: Some("- Q: A".to_string()),
            ..ChatMessage::default()
        });
        assert!(!state.is_active_clarify_card_key("project:c-1:2:0"));
    }
}
