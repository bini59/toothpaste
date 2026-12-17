use crate::shell::DesktopShell;
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{PillTone, format_relative_time, pill_badge, text_secondary_size};
use chrono::Local;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{
    Disableable as _, Icon, IconName, InteractiveElementExt as _, Sizable as _, StyledExt as _,
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, Image, ImageFormat, InteractiveElement as _, IntoElement,
    MouseButton, ObjectFit, ParentElement as _, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, div, hsla, img, point, prelude::FluentBuilder as _, px,
    relative, rems,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::task::AbortHandle;
use tp_core::{
    CHAT_BUBBLE_MAX_WIDTH_RATIO, ChatAttachment, ChatBubbleAlignment, ChatDraftKey, ChatDraftStore,
    ChatDraftTarget, ChatLiveTurn, ChatMessage, ChatMessagesResponse, ChatScrollAction,
    ChatScrollTracker, ChatStreamConnection, ChatToolStatus, Conversation, DraftAttachment,
    HtmlArtifactKind, MarkdownSegment, Project, ServerProfile, chat_bubble_alignment,
    encode_hash_segment, filter_and_group_conversations, format_artifact_size, html_artifact_kind,
    is_html_artifact_attachment, new_chat_repo_path_ok, parse_markdown_segments, profile_web_url,
    project_supports_new_chat_repo_picker, resolve_new_chat_repo,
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
    pub name: String,
    pub image: Arc<Image>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct ImageViewerModal {
    pub items: Vec<ImageViewerEntry>,
    pub index: usize,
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
    pub conversation_search_query: String,
    pub pending_clear_search_input: bool,
    /// True when the user explicitly clicked "새 대화" to compose a new (uncreated) thread.
    /// Prevents background conversation refreshes from auto-selecting the first existing thread.
    pub new_draft_mode: bool,

    pub thread: Option<ChatMessagesResponse>,
    pub thread_loading: bool,
    pub thread_error: Option<String>,

    pub live_turn: Option<ChatLiveTurn>,
    pub stream_abort: Option<AbortHandle>,
    pub fallback_poll_abort: Option<AbortHandle>,
    pub stream_seq: u64,

    pub send_error: Option<String>,
    pub stopping: bool,

    // Conversation management (rename / delete)
    pub renaming_conversation_id: Option<String>,
    pub rename_busy: bool,
    pub confirm_delete_conversation_id: Option<String>,
    pub delete_busy: bool,

    // Isolated per-(profile, project, conversation | NewDraft) drafts & in-flight sends
    pub drafts: ChatDraftStore,
    pub active_draft_key: Option<ChatDraftKey>,
    pub pending_composer_sync: bool,
    pub syncing_composer_input: bool,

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

    // Independent timeline scroll state & tail-following tracker
    pub timeline_scroll_handle: ScrollHandle,
    pub scroll_tracker: ChatScrollTracker,
}

impl Drop for ChatViewState {
    fn drop(&mut self) {
        self.abort_stream();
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
        }
    }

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

    pub fn is_active_sending(&self) -> bool {
        self.active_draft_key
            .as_ref()
            .is_some_and(|key| self.drafts.is_sending(key))
    }

    pub fn can_send(&self) -> bool {
        if self.selected_project_id.is_none()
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

    /// Flush the current composer text & attachments into the previous `active_draft_key`,
    /// switch `active_draft_key` to `next_key`, restore `draft_attachments` & `draft_images`,
    /// and mark `pending_composer_sync` when the key changed.
    pub fn switch_active_draft(
        &mut self,
        next_key: Option<ChatDraftKey>,
        current_composer_text: &str,
    ) -> Option<String> {
        if self.active_draft_key == next_key {
            return None;
        }
        if !self.pending_composer_sync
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
            self.pending_composer_sync = true;
            Some(draft.text)
        } else {
            self.draft_attachments.clear();
            self.draft_images.clear();
            self.pending_composer_sync = true;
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

    pub fn clear_transient_ui(&mut self) {
        self.renaming_conversation_id = None;
        self.rename_busy = false;
        self.confirm_delete_conversation_id = None;
        self.delete_busy = false;
        self.image_viewer = None;
        self.attachment_notice = None;
        self.expanded_artifact_code.clear();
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
                    if !self.conversation_search_query.is_empty() {
                        self.conversation_search_query.clear();
                        self.pending_clear_search_input = true;
                    }
                    self.pending_conversation_target = None;
                    self.thread = None;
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
                        .or_else(|| convs.first().map(|c| c.id.clone()))
                };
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
                } else {
                    self.abort_stream();
                    self.selected_conversation_id = None;
                    self.thread = None;
                    self.live_turn = None;
                    let action = self.scroll_tracker.reset();
                    self.apply_timeline_scroll_action(action);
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
        self.conversation_search_query.clear();
        self.pending_clear_search_input = false;
        self.new_draft_mode = false;
        self.thread = None;
        self.thread_loading = false;
        self.thread_error = None;
        self.live_turn = None;
        self.send_error = None;
        self.stopping = false;
        self.renaming_conversation_id = None;
        self.rename_busy = false;
        self.confirm_delete_conversation_id = None;
        self.delete_busy = false;
        self.active_draft_key = None;
        self.pending_composer_sync = true;
        self.draft_attachments.clear();
        self.draft_images.clear();
        self.cached_images.clear();
        self.cached_artifacts.clear();
        self.cached_svg_previews.clear();
        self.expanded_artifact_code.clear();
        self.image_viewer = None;
        self.attachment_notice = None;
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

    // Left pane: conversation list for the active project
    let left_pane = render_left_pane(state, &shell.chat_search_input, &palette, cx);

    // Right pane: message timeline + streaming bubble + composer
    let right_pane = render_thread_pane(
        state,
        web_url,
        composer_input,
        &shell.chat_rename_input,
        &theme,
        cx,
    );

    h_flex()
        .items_stretch()
        .flex_1()
        .size_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .child(left_pane)
        .child(right_pane)
        .into_any_element()
}

fn render_left_pane(
    state: &ChatViewState,
    search_input: &Entity<InputState>,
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
        let now = Local::now();
        let grouped = filter_and_group_conversations(
            &state.conversations,
            &state.conversation_search_query,
            &now,
        );
        if grouped.is_empty() {
            conv_list = conv_list.child(
                div()
                    .px_3()
                    .py_6()
                    .text_center()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child("검색 결과가 없어요"),
            );
        } else {
            let mut item_idx = 0usize;
            for (group_idx, section) in grouped.into_iter().enumerate() {
                let mut group_col = v_flex().gap_1().child(
                    div()
                        .px_2p5()
                        .when(group_idx > 0, |d| d.pt_2())
                        .when(group_idx == 0, |d| d.pt_0p5())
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
                    let active =
                        state.selected_conversation_id.as_deref() == Some(conv.id.as_str());
                    let title = if conv.title.trim().is_empty() {
                        "제목 없는 대화".to_string()
                    } else {
                        conv.title.clone()
                    };
                    let unread = conv.unread.unwrap_or(0);
                    let running = conv.running.unwrap_or(0) > 0;
                    let time_label = format_relative_time(&conv.updated_at);

                    group_col = group_col.child(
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
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_chat_conversation(cid.clone(), cx);
                                this.sync_pending_chat_composer(window, cx);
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

                conv_list = conv_list.child(group_col);
            }
        }
    }

    v_flex()
        .w(rems(19.5))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .overflow_hidden()
        .border_r_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .child(
            v_flex()
                .flex_shrink_0()
                .gap_2()
                .p_3()
                .border_b_1()
                .border_color(palette.border)
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .font_semibold()
                                .text_color(palette.text_muted)
                                .child("대화 목록"),
                        )
                        .child({
                            let in_new_draft = state.selected_project_id.is_some()
                                && state.selected_conversation_id.is_none();
                            let btn = Button::new("chat-new-conv")
                                .icon(IconName::Plus)
                                .disabled(state.selected_project_id.is_none())
                                .label("새 대화")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_new_chat_draft(window, cx);
                                }));
                            if in_new_draft {
                                btn.primary()
                            } else {
                                btn.secondary()
                            }
                        }),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap_1p5()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.background)
                        .px_2p5()
                        .py_0p5()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(palette.text_muted)
                                .child(Icon::new(IconName::Search).size(rems(0.9))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(search_input).small().appearance(false)),
                        )
                        .when(!state.conversation_search_query.is_empty(), |row| {
                            row.child(
                                Button::new("chat-conv-search-clear")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Close)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_chat_search(window, cx);
                                    })),
                            )
                        }),
                ),
        )
        .child(conv_list)
        .into_any_element()
}

fn render_thread_pane(
    state: &ChatViewState,
    web_url: Option<String>,
    composer_input: &Entity<TextareaState>,
    rename_input: &Entity<InputState>,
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
            for (msg_idx, msg) in visible_messages.into_iter().enumerate() {
                timeline_content = timeline_content.child(render_chat_message(
                    msg_idx,
                    msg,
                    state,
                    web_url.as_deref(),
                    theme,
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
            web_url.as_deref(),
            theme,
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
    let can_send = state.can_send();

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
    let composer = v_flex()
        .flex_shrink_0()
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
        .when_some(draft_strip, |col, strip| col.child(strip))
        .child(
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
        )
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    h_flex()
                        .items_center()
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
                            Button::new("chat-paste-clipboard")
                                .secondary()
                                .icon(IconName::Copy)
                                .disabled(!can_send)
                                .label("클립보드 이미지")
                                .tooltip(format!(
                                    "{}로 이미지 붙여넣기",
                                    crate::ui::paste_shortcut_label()
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.paste_chat_clipboard_attachments(cx);
                                })),
                        )
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child(format!(
                                    "Enter / {} 전송 · Shift+Enter 줄바꿈",
                                    crate::ui::send_shortcut_label()
                                )),
                        ),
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
    let is_renaming = active_conv_id
        .as_deref()
        .is_some_and(|cid| state.renaming_conversation_id.as_deref() == Some(cid));
    let is_confirming_delete = active_conv_id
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
                        .child(div().w(rems(20.0)).child(Input::new(rename_input)))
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
                        .into_any_element()
                })
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .when_some(
                            cid_for_rename.filter(|_| !is_renaming),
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
                            cid_for_delete.filter(|_| !is_confirming_delete),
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

    v_flex()
        .flex_1()
        .h_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .bg(palette.background)
        .child(header_bar)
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
    state: &ChatViewState,
    web_url: Option<&str>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let alignment = chat_bubble_alignment(&msg.role);
    let is_user = alignment == ChatBubbleAlignment::End;
    let body_text = msg.text.as_deref().unwrap_or("");

    if alignment == ChatBubbleAlignment::Center && !msg.failed && msg.attachments.is_empty() {
        let label = if body_text.trim().is_empty() {
            "대화를 압축하는 중이에요".to_string()
        } else {
            body_text.to_string()
        };
        return h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .py_2()
            .child(div().flex_1().h(px(1.0)).bg(palette.border))
            .child(
                div()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child(label),
            )
            .child(div().flex_1().h(px(1.0)).bg(palette.border))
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

    let mut card = v_flex()
        .min_w_0()
        .max_w(relative(CHAT_BUBBLE_MAX_WIDTH_RATIO))
        .when(has_artifact_card, |c| c.w_full())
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
                        v_flex()
                            .id(("chat-img-thumb", id_key))
                            .cursor_pointer()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.background)
                            .overflow_hidden()
                            .hover(|s| s.border_color(palette.primary))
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
                        .into_any_element(),
                    _ => div()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.background)
                        .px_3()
                        .py_4()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(format!("{att_name} 불러오는 중…"))
                        .into_any_element(),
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
                        v_flex()
                            .id(("chat-svg-thumb", id_key))
                            .cursor_pointer()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.background)
                            .overflow_hidden()
                            .hover(|s| s.border_color(palette.primary))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_chat_artifact_full_view(
                                    open_url.clone(),
                                    open_name.clone(),
                                    HtmlArtifactKind::Svg,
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
                                    .child(pill_badge("SVG", PillTone::Info, &palette, None)),
                            )
                            .into_any_element()
                    }
                    _ => div()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.background)
                        .px_3()
                        .py_4()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(format!("{att_name} 미리보기 불러오는 중…"))
                        .into_any_element(),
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

    let url_toggle = att.url.clone();
    let url_dl = att.url.clone();
    let name_dl = att.name.clone();
    let url_preview = att.url.clone();
    let name_preview = att.name.clone();

    v_flex()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden()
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
                            Button::new(("artifact-preview", id_key))
                                .primary()
                                .icon(IconName::ExternalLink)
                                .label("브라우저 미리보기")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.preview_chat_artifact_in_browser(
                                        url_preview.clone(),
                                        name_preview.clone(),
                                        kind,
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
        .min_w_0()
        .max_w(relative(CHAT_BUBBLE_MAX_WIDTH_RATIO))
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
                        .min_w_0()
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
        state.pending_composer_sync = false;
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
        state.pending_composer_sync = false;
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
        assert_eq!(resolve_svg_inline_display(None), SvgInlineDisplay::FallbackCard);
        assert_eq!(
            resolve_svg_inline_display(Some(&CachedSvgPreview::Loading)),
            SvgInlineDisplay::Loading
        );
        assert_eq!(
            resolve_svg_inline_display(Some(&CachedSvgPreview::Fallback("bad svg".to_string()))),
            SvgInlineDisplay::FallbackCard
        );
        let ready = CachedSvgPreview::Ready {
            image: Arc::new(Image::from_bytes(ImageFormat::Png, vec![0x89, b'P', b'N', b'G'])),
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
}
