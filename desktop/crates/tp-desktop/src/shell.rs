use crate::app_menu::{AppMenuState, install_app_menus};
use crate::automations_view::{
    AutomationsSubView, AutomationsViewState, ROUTINE_RUNS_PAGE_LIMIT, RoutineBuilderMode,
    RoutineBuilderPaneMode, RoutineInputs, render_automations_view,
};
use crate::blocked_view::{BlockedViewState, render_blocked_view};
use crate::board_view::{
    BoardOverrideKind, BoardOverrideModal, BoardReviewModal, BoardViewState,
    render_board_override_modal, render_board_review_modal, render_board_view,
    render_project_board_view,
};
use crate::chat_view::{
    ArtifactPreviewLoadingTarget, CachedArtifactSource, CachedAttachmentImage, CachedSvgPreview,
    ChatViewState, ConversationsLoadedAction, ImageViewerEntry, ImageViewerModal,
    MainComposerBtwAction, ProjectsLoadedAction, image_format_from_mime_or_name,
    render_chat_archive_modal, render_chat_memory_modal, render_chat_search_modal,
    render_chat_view,
};
use crate::command_palette::{
    CommandPaletteState, current_palette_results, render_command_palette,
};
use crate::compat_banner::{
    render_app_update_banner, render_compatibility_banner, render_compatibility_modal,
};
use crate::context_menu::{
    ContextMenuAction, ContextMenuItem, ContextMenuState, ReleaseDeployMenuAction,
    TextInputContextMenuCapabilities, TextInputTarget, build_sidebar_project_menu_items,
    build_text_input_menu_items, render_context_menu_overlay,
};
use crate::gardener_view::{
    FindingFilter, GardenerTab, GardenerViewState, RepoErrorState, create_gardener_dismiss_input,
    render_gardener_view,
};
use crate::global_chat_view::{
    GlobalChatViewState, render_global_chat_archive_modal, render_global_chat_view,
};
use crate::help_view::{HelpViewState, render_help_view};
use crate::image_viewer::{
    AnnotationColorId, AnnotationSize, AnnotationTool, IMAGE_VIEWER_COPY_FEEDBACK_SECS,
    ImageViewerApplyMode, ImageViewerKeyAction, ImageViewerTarget, PendingViewerAction,
    ViewerPoint, ViewerSize, annotated_file_name, composite_annotated_png, pinch_zoom,
    prepare_clipboard_image_png, render_image_viewer_modal, resolve_image_viewer_key_action,
    wheel_zoom,
};
use crate::inbox_view::{InboxViewState, render_inbox_view};
use crate::milestones_view::{
    MilestonesViewState, OtherSubtasksConflictModal, render_milestones_view,
    render_other_subtasks_modal,
};
use crate::model_eval_view::{
    MAX_BENCHMARK_CANDIDATES, ModelEvalMode, ModelEvalViewState, build_benchmark_catalog_options,
};
use crate::monitoring_view::{MetricsSubTab, MonitoringViewState, render_monitoring_view};
use crate::office_view::{OfficeViewState, render_office_view};
use crate::onboard_modal::{OnboardModalState, render_onboard_modal};
use crate::profile_modal::{DeviceFlowState, ProbeState, ProfileModalState, render_profile_modal};
use crate::project_settings_view::{ProjectSettingsState, render_project_settings_view};
use crate::release_view::{ReleaseConfirmAction, ReleaseViewState, render_release_view};
use crate::settings_view::{
    AppUpdatePhase, AppUpdateState, GlobalSettingsSection, GlobalSettingsState,
    render_settings_view,
};
use crate::start_update_view::{render_server_update_view, render_start_view};
use crate::svg_preview::{RasterizedSvg, SVG_PREVIEW_MAX_INPUT_BYTES, rasterize_svg_preview};
use crate::switcher::{
    ActiveConnectionIndicator, ConnectionDotTone, SidebarMoreIndicator, more_menu_top_offset,
    render_sidebar_footer, render_switcher_dropdown, render_switcher_trigger,
};
use crate::theme::{ThemePreference, TpTheme, apply_tp_theme, profile_color_tokens};
use crate::tickets_view::{TicketsViewState, render_tickets_view};
use crate::tray::{
    TrayAction, TrayController, TrayRouteTarget, build_tray_menu_model, effective_tray_visible,
};
use crate::ui::{PendingInputSync, PillTone, pill_badge, server_color_badge, text_secondary_size};
use crate::usage_card::{UsageCardState, render_usage_card_section};
use crate::webview_preview::{
    PreviewArtifactRequest, PreviewContentKind, WebViewPreviewController, WebViewPreviewError,
    is_webview_runtime_available,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Copy as InputCopy, Cut as InputCut, InputEvent, InputState, Paste as InputPaste,
    SelectAll as InputSelectAll, TextareaState,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    Disableable as _, Icon, IconName, Sizable as _, StyledExt as _, TitleBar, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardEntry, ClipboardItem, Context, Entity,
    ExternalPaths, FocusHandle, Focusable as _, Image, ImageFormat, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, NavigationDirection, ParentElement as _,
    PathPromptOptions, Pixels, Point, Render, StatefulInteractiveElement as _, Styled as _,
    Subscription, SystemNotification, Window, div, prelude::FluentBuilder as _, px, rems,
};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;
use tp_core::{
    ActiveProfileSession, ActiveProfileStreamEvent, AgentConf, AgentUsage, ApiClientConfig,
    AppUpdater, ApproveRequest, CHAT_FALLBACK_POLL_DELAY_MS, COMPOSER_MAX_FILE_BYTES,
    DEFAULT_CHAT_PAGE_LIMIT,
    ChatBtwPromoteRequest,
    ChatBtwPromoteResponse, ChatBtwSendResponse, ChatBtwStreamEvent, ChatCompactionsResponse,
    ChatDraftKey, ChatDraftTarget, ChatLiveTurn, ChatMessagesResponse, ChatResetResponse,
    ChatScrollAction, ChatSearchResponse, ChatStreamConnection, ChatStreamEvent,
    ChatThreadSyncAction, CompactionPeriod, ConfigHistoryKind, ConfigHistoryRow,
    Conversation, CoreError, DEFAULT_UI_SCALE_PERCENT, DashboardState, DeployRequest, DevCheck,
    DeviceLoginPollResult, DownloadProgress, DownloadedUpdate, DraftAttachment,
    EvaluateCapabilitiesOptions, EventRow, GardenMode, GardenerFindingsResponse,
    GardenerOverviewResponse,
    GardenerProposalApproveResponse, GardenerProposalDismissResponse, GardenerProseAuditResponse,
    GardenerRunLogResponse, GardenerRunStatus, GardenerRunTriggerResponse, RequestToken,
    GardenerRunsResponse,
    HTML_ARTIFACT_MAX_BYTES, HtmlArtifactKind, InboxDestination, InboxPriorityFilter, InboxScope,
    InboxTarget, LanMeOutcome, MetricMarker,
    MetricsReport, ModelEvalDays, ModelEvalLiveResponse, ModelEvalRole, ModelEvalRunDetail,
    ModelEvalRunsResponse, ModelEvalStartRequest, ModelEvalStartResponse, ModelEvalStopResponse,
    ModelEvalSuitesResponse, MultiInboxHub,
    MultiInboxProfileInput, MultiInboxSnapshot, NativeNotificationTracker, PaletteTarget,
    ProfileConnectionStatus,
    ProfileStore, Project, ProjectMemory, ProjectMemorySaveResponse, ReplyRequest, Review,
    ReviewFindingStatus, Routine,
    RoutineBuilderApplyResponse, RoutineBuilderCreateResponse, RoutineBuilderMessage,
    RoutineBuilderMessagesResponse,
    RoutineCreatePayload, RoutineDetailResponse, RoutineDraft, RoutineRunDetailResponse,
    RoutineRunNowResponse, RoutineRunStopResponse, RoutineRunsResponse, RoutineUpdatePayload,
    RoutinesResponse, ServerMeta, ServerMetaProbe, ServerProfile, SystemJobLog,
    SystemJobsResponse, TickAutomationsResponse, TicketHistoryDetail, TpClient,
    UpdateCheckResult, UpsertProfileInput, active_turn_role, apply_done_to_thread,
    apply_downloaded_update, build_artifact_preview_html, build_chat_send_files,
    build_compatibility_dismiss_key, build_repo_garden_patch, chat_agent_select_effort,
    chat_agent_select_model, chat_agent_select_tool, config_scope_kind,
    decode_hash_segment,
    encode_hash_segment, evaluate_server_capabilities, find_milestone, format_artifact_size,
    html_artifact_kind,
    infer_content_type,
    is_image_filename, latest_readable_assistant_message_id, mark_inbox_target_read,
    mark_multi_profile_all_read, mark_multi_profile_info_read, merge_latest_thread,
    merge_older_thread_page, merge_scoped_inbox,
    normalize_profile_url, normalize_ui_scale_percent, parse_btw_command, parse_ticket_history,
    plan_chat_thread_sync, plan_open_inbox_item, preflight_update_install, profile_web_url,
    sort_projects_with_stars, step_ui_scale_down, step_ui_scale_up, summarize_profile_switcher,
    summarize_tray_badge, validate_draft_attachments, validate_replace_draft_attachment,
};

gpui_kit::actions!(
    tp_desktop,
    [
        ZoomIn,
        ZoomOut,
        ZoomReset,
        OpenCommandPalette,
        PasteChatClipboard,
        NavigateBack,
        NavigateForward,
        SwitchProfile1,
        SwitchProfile2,
        SwitchProfile3,
        SwitchProfile4,
        SwitchProfile5,
        SwitchProfile6,
        SwitchProfile7,
        SwitchProfile8,
        SwitchProfile9,
    ]
);

pub const DESKTOP_SHELL_KEY_CONTEXT: &str = "DesktopShell";

const TITLE_BAR_HEIGHT: Pixels = px(36.);

pub const TP_APP_VERSION: &str = match option_env!("TP_RELEASE_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => match option_env!("TP_APP_VERSION") {
        Some(v) if !v.is_empty() => v,
        _ => "",
    },
};

pub fn update_check_current_version() -> &'static str {
    if TP_APP_VERSION.is_empty() {
        env!("CARGO_PKG_VERSION")
    } else {
        TP_APP_VERSION
    }
}

pub fn display_app_version() -> String {
    if TP_APP_VERSION.is_empty() {
        format!("개발 빌드 (v{})", env!("CARGO_PKG_VERSION"))
    } else {
        TP_APP_VERSION.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectTab {
    Chat,
    Board,
    Tickets,
    Blocked,
    Milestones,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitoringSection {
    Hub,
    Metrics,
    ModelEval,
    Dispatch,
    Reviews,
    Deploy,
    Cleanup,
    Log,
    SystemJobs,
    SettingsHistory,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavRoute {
    Inbox,
    GlobalChat {
        conversation_id: Option<String>,
    },
    Board {
        ticket_key: Option<String>,
        ticket_gid: Option<String>,
        project_id: Option<String>,
    },
    Tickets,
    Blocked {
        project_id: Option<String>,
        ticket_gid: Option<String>,
    },
    Milestones {
        milestone_gid: Option<String>,
    },
    Release,
    Office,
    Automations,
    Gardener,
    Monitoring(MonitoringSection),
    Help,
    Start,
    Update,
    Project {
        project_id: String,
        tab: ProjectTab,
        conversation_id: Option<String>,
    },
    Settings,
    WebRoute {
        label: String,
        hash: String,
    },
}

/// Stateless/SSE routes that can be navigated to directly via `DesktopShell::set_route`
/// without a dedicated `open_*` entrypoint.
///
/// Loader-backed or sub-view routes (`Office`, `Settings`, `Monitoring`, `Help`, `Start`,
/// `Update`, `Automations`, `Gardener`, `Blocked`, `Project`) are intentionally excluded
/// so callers cannot bypass their `open_*` entrypoints at compile time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectNavRoute {
    Inbox,
    GlobalChat {
        conversation_id: Option<String>,
    },
    Board {
        ticket_key: Option<String>,
        ticket_gid: Option<String>,
        project_id: Option<String>,
    },
    Tickets,
    Milestones {
        milestone_gid: Option<String>,
    },
    Release,
}

impl From<DirectNavRoute> for NavRoute {
    fn from(route: DirectNavRoute) -> Self {
        match route {
            DirectNavRoute::Inbox => Self::Inbox,
            DirectNavRoute::GlobalChat { conversation_id } => Self::GlobalChat { conversation_id },
            DirectNavRoute::Board {
                ticket_key,
                ticket_gid,
                project_id,
            } => Self::Board {
                ticket_key,
                ticket_gid,
                project_id,
            },
            DirectNavRoute::Tickets => Self::Tickets,
            DirectNavRoute::Milestones { milestone_gid } => Self::Milestones { milestone_gid },
            DirectNavRoute::Release => Self::Release,
        }
    }
}

impl NavRoute {
    pub fn hash(&self) -> String {
        match self {
            Self::Inbox => "#inbox".to_string(),
            Self::GlobalChat { conversation_id } => match conversation_id {
                Some(id) if !id.trim().is_empty() => {
                    format!("#chat/{}", encode_hash_segment(id.trim()))
                }
                _ => "#chat".to_string(),
            },
            Self::Board { ticket_key, .. } => match ticket_key {
                Some(key) if !key.trim().is_empty() => {
                    format!("#board/{}", encode_hash_segment(key.trim()))
                }
                _ => "#board".to_string(),
            },
            Self::Tickets => "#tickets".to_string(),
            Self::Blocked {
                project_id,
                ticket_gid,
            } => match (project_id, ticket_gid) {
                (Some(pid), Some(gid)) if !pid.is_empty() && !gid.is_empty() => {
                    format!(
                        "#projects/{}/blocked/{}",
                        encode_hash_segment(pid),
                        encode_hash_segment(gid)
                    )
                }
                (Some(pid), _) if !pid.is_empty() => {
                    format!("#projects/{}/blocked", encode_hash_segment(pid))
                }
                _ => "#board".to_string(),
            },
            Self::Milestones { milestone_gid } => match milestone_gid {
                Some(gid) if !gid.trim().is_empty() => {
                    format!("#milestones/{}", encode_hash_segment(gid.trim()))
                }
                _ => "#milestones".to_string(),
            },
            Self::Release => "#release".to_string(),
            Self::Office => "#office".to_string(),
            Self::Automations => "#automations".to_string(),
            Self::Gardener => "#gardener".to_string(),
            Self::Monitoring(sec) => match sec {
                MonitoringSection::Hub => "#monitoring".to_string(),
                MonitoringSection::Metrics => "#metrics".to_string(),
                MonitoringSection::ModelEval => "#model-eval".to_string(),
                MonitoringSection::Dispatch => "#dispatch".to_string(),
                MonitoringSection::Reviews => "#reviews".to_string(),
                MonitoringSection::Deploy => "#deploy".to_string(),
                MonitoringSection::Cleanup => "#cleanup".to_string(),
                MonitoringSection::Log => "#log".to_string(),
                MonitoringSection::SystemJobs => "#jobs".to_string(),
                MonitoringSection::SettingsHistory => "#history".to_string(),
            },
            Self::Help => "#help".to_string(),
            Self::Start => "#start".to_string(),
            Self::Update => "#update".to_string(),
            Self::Project {
                project_id,
                tab,
                conversation_id,
            } => {
                if project_id.is_empty() {
                    return "#projects".to_string();
                }
                let enc_pid = encode_hash_segment(project_id);
                match tab {
                    ProjectTab::Chat => match conversation_id {
                        Some(c) if !c.is_empty() => {
                            format!("#projects/{enc_pid}/chat/{}", encode_hash_segment(c))
                        }
                        _ => format!("#projects/{enc_pid}/chat"),
                    },
                    ProjectTab::Board => format!("#projects/{enc_pid}/board"),
                    ProjectTab::Tickets => format!("#projects/{enc_pid}/tickets"),
                    ProjectTab::Blocked => format!("#projects/{enc_pid}/blocked"),
                    ProjectTab::Milestones => format!("#projects/{enc_pid}/milestones"),
                    ProjectTab::Settings => format!("#projects/{enc_pid}/settings"),
                }
            }
            Self::Settings => "#settings".to_string(),
            Self::WebRoute { hash, .. } => hash.clone(),
        }
    }

    pub fn titlebar_label(&self, projects: &[Project]) -> String {
        match self {
            Self::Inbox => "수신함".to_string(),
            Self::GlobalChat { .. } => "전체 대화".to_string(),
            Self::Board { ticket_key, .. } => match ticket_key {
                Some(key) if !key.trim().is_empty() => format!("보드 · {}", key.trim()),
                _ => "보드".to_string(),
            },
            Self::Tickets => "전체 티켓".to_string(),
            Self::Blocked { .. } => "막힘 티켓".to_string(),
            Self::Milestones { milestone_gid } => match milestone_gid {
                Some(gid) if !gid.trim().is_empty() => "마일스톤 상세".to_string(),
                _ => "마일스톤".to_string(),
            },
            Self::Release => "배포".to_string(),
            Self::Office => "작업실".to_string(),
            Self::Automations => "자동화".to_string(),
            Self::Gardener => "정원사".to_string(),
            Self::Monitoring(sec) => match sec {
                MonitoringSection::Hub => "모니터링".to_string(),
                MonitoringSection::Metrics => "모니터링 · 지표".to_string(),
                MonitoringSection::ModelEval => "모니터링 · 모델 평가".to_string(),
                MonitoringSection::Dispatch => "모니터링 · 배차 담당".to_string(),
                MonitoringSection::Reviews => "모니터링 · 리뷰어".to_string(),
                MonitoringSection::Deploy => "모니터링 · 배포 담당".to_string(),
                MonitoringSection::Cleanup => "모니터링 · 청소부".to_string(),
                MonitoringSection::Log => "모니터링 · 전체 로그".to_string(),
                MonitoringSection::SystemJobs => "모니터링 · 시스템 자동화".to_string(),
                MonitoringSection::SettingsHistory => "모니터링 · 설정 이력".to_string(),
            },
            Self::Help => "도움말".to_string(),
            Self::Start => "시작하기".to_string(),
            Self::Update => "서버 업데이트".to_string(),
            Self::Project {
                project_id, tab, ..
            } => {
                let project_name = projects
                    .iter()
                    .find(|p| p.id == *project_id)
                    .map(|p| p.name.as_str())
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or(project_id.as_str());
                let tab_label = match tab {
                    ProjectTab::Chat => "채팅",
                    ProjectTab::Board => "보드",
                    ProjectTab::Tickets => "전체 티켓",
                    ProjectTab::Blocked => "막힘",
                    ProjectTab::Milestones => "마일스톤",
                    ProjectTab::Settings => "설정",
                };
                if project_name.is_empty() {
                    tab_label.to_string()
                } else {
                    format!("{project_name} · {tab_label}")
                }
            }
            Self::Settings => "설정".to_string(),
            Self::WebRoute { label, .. } => label.clone(),
        }
    }

    pub fn more_menu_active_label(&self) -> Option<&'static str> {
        match self {
            Self::Milestones { .. } => Some("마일스톤"),
            Self::Gardener => Some("정원사"),
            Self::Office => Some("작업실"),
            Self::Monitoring(MonitoringSection::ModelEval) => None,
            Self::Monitoring(_) => Some("모니터링"),
            Self::Help => Some("도움말"),
            Self::Start => Some("시작하기"),
            Self::Update => Some("업데이트"),
            Self::Inbox
            | Self::GlobalChat { .. }
            | Self::Board { .. }
            | Self::Tickets
            | Self::Blocked { .. }
            | Self::Release
            | Self::Automations
            | Self::Project { .. }
            | Self::Settings
            | Self::WebRoute { .. } => None,
        }
    }

    pub fn is_more_menu_route(&self) -> bool {
        self.more_menu_active_label().is_some()
    }
}

const MAX_ROUTE_HISTORY: usize = 100;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RouteHistory {
    pub(crate) back_stack: Vec<NavRoute>,
    pub(crate) forward_stack: Vec<NavRoute>,
}

impl RouteHistory {
    pub(crate) fn push(&mut self, current: &NavRoute, next: &NavRoute) {
        if current == next {
            return;
        }
        if self.back_stack.last() != Some(current) {
            self.back_stack.push(current.clone());
            if self.back_stack.len() > MAX_ROUTE_HISTORY {
                self.back_stack.remove(0);
            }
        }
        self.forward_stack.clear();
    }

    pub(crate) fn go_back(&mut self, current: &NavRoute) -> Option<NavRoute> {
        let prev = self.back_stack.pop()?;
        if self.forward_stack.last() != Some(current) {
            self.forward_stack.push(current.clone());
            if self.forward_stack.len() > MAX_ROUTE_HISTORY {
                self.forward_stack.remove(0);
            }
        }
        Some(prev)
    }

    pub(crate) fn go_forward(&mut self, current: &NavRoute) -> Option<NavRoute> {
        let next = self.forward_stack.pop()?;
        if self.back_stack.last() != Some(current) {
            self.back_stack.push(current.clone());
            if self.back_stack.len() > MAX_ROUTE_HISTORY {
                self.back_stack.remove(0);
            }
        }
        Some(next)
    }

    pub(crate) fn can_go_back(&self) -> bool {
        !self.back_stack.is_empty()
    }

    pub(crate) fn can_go_forward(&self) -> bool {
        !self.forward_stack.is_empty()
    }

    pub(crate) fn last_back(&self) -> Option<&NavRoute> {
        self.back_stack.last()
    }

    pub(crate) fn clear(&mut self) {
        self.back_stack.clear();
        self.forward_stack.clear();
    }

    pub(crate) fn milestone_detail_back_label(&self) -> &'static str {
        match self.last_back() {
            None
            | Some(NavRoute::Milestones {
                milestone_gid: None,
            }) => "← 마일스톤 목록",
            Some(_) => "← 돌아가기",
        }
    }

    pub(crate) fn navigate_back_from_milestone_detail(
        &mut self,
        current: &NavRoute,
    ) -> (NavRoute, bool) {
        if let Some(prev) = self.go_back(current) {
            (prev, false)
        } else {
            let fallback = NavRoute::Milestones {
                milestone_gid: None,
            };
            self.push(current, &fallback);
            (fallback, true)
        }
    }
}

pub(crate) type SettingsCallbackFn =
    Box<dyn FnOnce(&mut DesktopShell, &mut Context<DesktopShell>) + Send>;

pub(crate) struct SettingsCallback(pub SettingsCallbackFn);

impl std::fmt::Debug for SettingsCallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SettingsCallback(..)")
    }
}

pub(crate) const CODE_BLOCK_COPY_FEEDBACK_SECS: u64 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CopiedCodeBlockState {
    key: Option<String>,
    generation: u64,
}

impl CopiedCodeBlockState {
    pub(crate) fn mark(&mut self, key: String) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.key = Some(key);
        self.generation
    }

    pub(crate) fn clear_if_generation(&mut self, generation: u64) -> bool {
        if self.generation == generation && self.key.is_some() {
            self.key = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn active_key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    pub(crate) fn reset(&mut self) {
        self.key = None;
        self.generation = self.generation.wrapping_add(1);
    }
}

#[derive(Debug)]
pub(crate) enum ShellAsyncEvent {
    InboxSnapshot(MultiInboxSnapshot),
    ClearCopiedCodeBlock(u64),
    ClearImageViewerCopyFeedback {
        target: ImageViewerTarget,
        generation: u64,
    },
    #[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
    TrayAction(TrayAction),
    NativeNotificationClicked(String),
    ActiveStream(ActiveProfileStreamEvent),
    InboxBatchReadDone {
        error: Option<String>,
    },
    TargetReadDone {
        profile_id: String,
    },
    DevicePollDone {
        base_url: String,
        pending_id: String,
        result: Result<(String, Option<String>), String>,
    },
    BoardActionDone {
        profile_id: String,
        ticket_gid: Option<String>,
        notice: Option<String>,
        error: Option<String>,
        state: Option<Box<DashboardState>>,
    },
    ChatProjectsLoaded {
        profile_id: String,
        req_seq: RequestToken,
        result: Result<Vec<Project>, String>,
    },
    ChatConversationsLoaded {
        profile_id: String,
        project_id: String,
        req_seq: RequestToken,
        result: Result<Vec<Conversation>, String>,
    },
    ChatThreadLoaded {
        profile_id: String,
        conversation_id: String,
        result: Result<ChatMessagesResponse, String>,
    },
    ChatOlderMessagesLoaded {
        profile_id: String,
        conversation_id: String,
        req_seq: RequestToken,
        result: Result<ChatMessagesResponse, String>,
    },
    ChatSendDone {
        profile_id: String,
        conversation_id: String,
        result: Result<i64, String>,
    },
    ChatAgentUpdated {
        profile_id: String,
        conversation_id: String,
        req_seq: RequestToken,
        result: Result<Conversation, String>,
    },
    ChatStopDone {
        profile_id: String,
        conversation_id: String,
        error: Option<String>,
    },
    ChatStreamEventReceived {
        seq: RequestToken,
        conversation_id: String,
        event: ChatStreamEvent,
    },
    ChatStreamDisconnected {
        seq: RequestToken,
        conversation_id: String,
    },
    ChatMainLoaded {
        profile_id: String,
        project_id: String,
        req_seq: RequestToken,
        target_conversation_id: Option<String>,
        result: Result<Conversation, String>,
    },
    ChatResetDone {
        profile_id: String,
        project_id: String,
        result: Result<ChatResetResponse, String>,
    },
    ChatMemoryLoaded {
        profile_id: String,
        project_id: String,
        req_seq: RequestToken,
        result: Result<ProjectMemory, String>,
    },
    ChatMemorySaved {
        profile_id: String,
        project_id: String,
        result: Result<ProjectMemorySaveResponse, String>,
    },
    ChatFtsSearchLoaded {
        profile_id: String,
        project_id: String,
        req_seq: RequestToken,
        result: Result<ChatSearchResponse, String>,
    },
    ChatBtwSendDone {
        profile_id: String,
        project_id: String,
        session_seq: RequestToken,
        optimistic_id: i64,
        client: TpClient,
        result: Result<ChatBtwSendResponse, String>,
    },
    ChatBtwStreamEventReceived {
        seq: RequestToken,
        thread_id: String,
        event: ChatBtwStreamEvent,
    },
    ChatBtwStreamDisconnected {
        seq: RequestToken,
        thread_id: String,
    },
    ChatBtwStopDone {
        profile_id: String,
        thread_id: String,
        error: Option<String>,
    },
    ChatBtwPromoteDone {
        profile_id: String,
        project_id: String,
        session_seq: RequestToken,
        message_id: i64,
        result: Result<ChatBtwPromoteResponse, String>,
    },
    AppUpdateCheckDone {
        result: Result<UpdateCheckResult, String>,
    },
    AppUpdateDownloadProgress(DownloadProgress),
    AppUpdateReadyToInstall {
        result: Result<DownloadedUpdate, String>,
    },
    AppUpdateInstallDone {
        result: Result<(), String>,
    },
    MilestoneDoneFinished {
        profile_id: String,
        parent_gid: String,
        cancel: bool,
        result: Result<Option<Box<DashboardState>>, CoreError>,
    },
    DevCheckDone {
        profile_id: String,
        gid: String,
        result: Result<DevCheck, String>,
        state: Option<Box<DashboardState>>,
    },
    DevStartDone {
        profile_id: String,
        gid: String,
        result: Result<Option<Box<DashboardState>>, CoreError>,
    },
    DevStopDone {
        profile_id: String,
        gid: String,
        error: Option<String>,
        state: Option<Box<DashboardState>>,
    },
    DevPollState {
        profile_id: String,
        state: Box<DashboardState>,
    },
    OfficeAnimTick,
    ReleaseActionDone {
        profile_id: String,
        notice: Option<String>,
        error: Option<String>,
        state: Option<Box<DashboardState>>,
    },
    UsageLoaded {
        profile_id: String,
        req_seq: RequestToken,
        result: Result<AgentUsage, String>,
    },
    TicketHistoryLoaded {
        profile_id: String,
        req_seq: RequestToken,
        result: Result<TicketHistoryDetail, String>,
    },
    RunStreamEventReceived {
        profile_id: String,
        req_seq: RequestToken,
        event: tp_core::RunStreamEvent,
    },
    RunStreamConnectionChanged {
        profile_id: String,
        req_seq: RequestToken,
        connection: tp_core::RunStreamConnection,
    },
    RunsActivityLoaded {
        profile_id: String,
        activities: tp_core::RunsActivityMap,
    },
    BlockedActionDone {
        profile_id: String,
        req_seq: RequestToken,
        notice: Option<String>,
        error: Option<String>,
        state: Option<Box<DashboardState>>,
    },
    BoardReviewsLoaded {
        profile_id: String,
        pr_url: String,
        result: Result<Vec<Review>, String>,
    },
    ChatRenameDone {
        profile_id: String,
        conversation_id: String,
        title: String,
        error: Option<String>,
    },
    ChatDeleteDone {
        profile_id: String,
        conversation_id: String,
        error: Option<String>,
    },
    ChatAttachmentImageLoaded {
        profile_id: String,
        url: String,
        name: String,
        content_type: String,
        result: Result<Vec<u8>, String>,
    },
    ChatSvgPreviewLoaded {
        profile_id: String,
        url: String,
        source: Option<String>,
        result: Result<RasterizedSvg, String>,
    },
    ChatArtifactSourceLoaded {
        profile_id: String,
        url: String,
        result: Result<String, String>,
    },
    ChatArtifactPreviewContentLoaded {
        profile_id: String,
        conversation_id: Option<String>,
        req_seq: RequestToken,
        url: String,
        name: String,
        kind: HtmlArtifactKind,
        mode: ArtifactPreviewMode,
        fallback_notice: Option<String>,
        result: Result<String, String>,
    },
    ChatArtifactBrowserPreviewReady {
        profile_id: String,
        conversation_id: Option<String>,
        req_seq: RequestToken,
        fallback_notice: Option<String>,
        result: Result<PathBuf, String>,
    },
    ChatAttachmentNotice {
        profile_id: String,
        target: ImageViewerTarget,
        notice: String,
    },
    ChatAttachmentError {
        profile_id: String,
        target: ImageViewerTarget,
        error: String,
    },
    ChatAttachmentExternalOpenReady {
        profile_id: String,
        target: ImageViewerTarget,
        result: Result<PathBuf, String>,
    },
    RoutinesLoaded {
        profile_id: String,
        result: Result<RoutinesResponse, String>,
    },
    RoutineDetailLoaded {
        profile_id: String,
        routine_id: String,
        result: Result<RoutineDetailResponse, String>,
    },
    RoutineRunsLoaded {
        profile_id: String,
        result: Result<RoutineRunsResponse, String>,
    },
    RoutineRunDetailLoaded {
        profile_id: String,
        run_id: i64,
        result: Result<RoutineRunDetailResponse, String>,
    },
    RoutineToggleDone {
        profile_id: String,
        routine_id: String,
        result: Result<Routine, String>,
    },
    RoutineDeleteDone {
        profile_id: String,
        routine_id: String,
        result: Result<String, String>,
    },
    RoutineRunNowDone {
        profile_id: String,
        routine_id: String,
        result: Result<RoutineRunNowResponse, String>,
    },
    RoutineRunStopDone {
        profile_id: String,
        run_id: i64,
        result: Result<RoutineRunStopResponse, String>,
    },
    RoutineBuilderCreateDone {
        profile_id: String,
        pending_text: Option<String>,
        result: Result<RoutineBuilderCreateResponse, String>,
    },
    RoutineBuilderMessagesLoaded {
        profile_id: String,
        chat_id: String,
        poll_seq: Option<RequestToken>,
        result: Result<RoutineBuilderMessagesResponse, String>,
    },
    RoutineBuilderSendDone {
        profile_id: String,
        chat_id: String,
        result: Result<i64, String>,
    },
    RoutineBuilderStopDone {
        profile_id: String,
        chat_id: String,
        result: Result<(), String>,
    },
    RoutineBuilderSaveDone {
        profile_id: String,
        run_now: bool,
        result: Result<RoutineBuilderApplyResponse, String>,
    },
    GardenerOverviewLoaded {
        profile_id: String,
        result: Result<GardenerOverviewResponse, String>,
    },
    GardenerRunsLoaded {
        profile_id: String,
        repo: String,
        status: Option<GardenerRunStatus>,
        append: bool,
        req_seq: RequestToken,
        result: Result<GardenerRunsResponse, String>,
    },
    GardenerRunLogLoaded {
        profile_id: String,
        run_id: i64,
        result: Result<GardenerRunLogResponse, String>,
    },
    GardenerPollTick {
        profile_id: String,
    },
    GardenerFindingsLoaded {
        profile_id: String,
        repo: String,
        status: FindingFilter,
        category: String,
        result: Result<GardenerFindingsResponse, String>,
    },
    GardenerGlobalToggleDone {
        profile_id: String,
        enabled: bool,
        result: Result<(), String>,
    },
    GardenerRepoPatchDone {
        profile_id: String,
        repo: String,
        notice: String,
        result: Result<(), String>,
    },
    GardenerManualRunDone {
        profile_id: String,
        repo: String,
        force: bool,
        result: Result<GardenerRunTriggerResponse, String>,
    },
    GardenerProseAuditDone {
        profile_id: String,
        repo: String,
        result: Result<GardenerProseAuditResponse, String>,
    },
    GardenerProposalApproveDone {
        profile_id: String,
        proposal_id: i64,
        result: Result<GardenerProposalApproveResponse, String>,
    },
    GardenerProposalDismissDone {
        profile_id: String,
        proposal_id: i64,
        result: Result<GardenerProposalDismissResponse, String>,
    },
    GardenerFindingUpdateDone {
        profile_id: String,
        finding_id: i64,
        status: ReviewFindingStatus,
        result: Result<(), String>,
    },
    MetricsLoaded {
        profile_id: String,
        result: Result<MetricsReport, String>,
    },
    MetricsComparisonLoaded {
        profile_id: String,
        marker_id: i64,
        days: i64,
        result: Result<MetricsReport, String>,
    },
    MetricMarkerCreated {
        profile_id: String,
        result: Result<MetricMarker, String>,
    },
    ChatCompactionsLoaded {
        profile_id: String,
        period: CompactionPeriod,
        result: Result<ChatCompactionsResponse, String>,
    },
    MonitoringReviewsLoaded {
        profile_id: String,
        result: Result<Vec<Review>, String>,
    },
    MonitoringEventsLoaded {
        profile_id: String,
        result: Result<Vec<EventRow>, String>,
    },
    TickAutomationsLoaded {
        profile_id: String,
        result: Result<TickAutomationsResponse, String>,
    },
    SystemJobsLoaded {
        profile_id: String,
        result: Result<SystemJobsResponse, String>,
    },
    SystemJobLogLoaded {
        profile_id: String,
        job_id: String,
        index: usize,
        result: Result<SystemJobLog, String>,
    },
    ConfigHistoryLoaded {
        profile_id: String,
        result: Result<Vec<ConfigHistoryRow>, String>,
    },
    ModelEvalLiveLoaded {
        profile_id: String,
        token: RequestToken,
        result: Result<ModelEvalLiveResponse, String>,
    },
    ModelEvalSuitesLoaded {
        profile_id: String,
        token: RequestToken,
        result: Result<ModelEvalSuitesResponse, String>,
    },
    ModelEvalRunsLoaded {
        profile_id: String,
        token: RequestToken,
        result: Result<ModelEvalRunsResponse, String>,
    },
    ModelEvalRunDetailLoaded {
        profile_id: String,
        token: RequestToken,
        run_id: i64,
        result: Result<ModelEvalRunDetail, String>,
    },
    ModelEvalStarted {
        profile_id: String,
        token: RequestToken,
        result: Result<ModelEvalStartResponse, String>,
    },
    ModelEvalStopped {
        profile_id: String,
        token: RequestToken,
        run_id: i64,
        result: Result<ModelEvalStopResponse, String>,
    },
    ModelEvalPolled {
        profile_id: String,
        token: RequestToken,
        target_run_id: Option<i64>,
        runs_result: Result<ModelEvalRunsResponse, String>,
        detail_result: Option<Result<ModelEvalRunDetail, String>>,
        finished: bool,
    },
    HelpGuideLoaded {
        profile_id: String,
        result: Result<String, String>,
    },
    ProfileMetaRefreshed {
        profile_id: String,
        url: String,
        probe: ServerMetaProbe,
    },
    SettingsCallback(SettingsCallback),
}

struct ProbeOutcome {
    url: String,
    meta: Option<ServerMeta>,
    meta_legacy: bool,
    local_no_auth: bool,
    probed_login: Option<String>,
    token_cleared: bool,
}

pub struct DesktopShell {
    pub(crate) runtime: Arc<tokio::runtime::Runtime>,
    http: reqwest::Client,
    pub(crate) store: Arc<ProfileStore>,
    inbox_hub: Arc<MultiInboxHub>,
    active_session: Arc<ActiveProfileSession>,
    switch_tx: mpsc::UnboundedSender<Option<MultiInboxProfileInput>>,
    sync_tx: mpsc::UnboundedSender<Vec<MultiInboxProfileInput>>,
    pub(crate) event_tx: mpsc::UnboundedSender<ShellAsyncEvent>,

    pub(crate) active_profile_id: Option<String>,
    cached_profile_inputs: Vec<MultiInboxProfileInput>,
    pub(crate) inbox_snapshot: MultiInboxSnapshot,
    pub(crate) inbox_state: InboxViewState,
    pub(crate) board_state: BoardViewState,
    pub(crate) tickets_state: TicketsViewState,
    pub(crate) blocked_state: BlockedViewState,
    pub(crate) palette_state: CommandPaletteState,
    pub(crate) usage_state: UsageCardState,
    pub(crate) chat_state: ChatViewState,
    pub(crate) global_chat_state: GlobalChatViewState,
    pub(crate) milestones_state: MilestonesViewState,
    pub(crate) release_state: ReleaseViewState,
    pub(crate) automations_state: AutomationsViewState,
    pub(crate) gardener_state: GardenerViewState,
    pub(crate) monitoring_state: MonitoringViewState,
    pub(crate) model_eval_state: ModelEvalViewState,
    pub(crate) office_state: OfficeViewState,
    pub(crate) help_state: HelpViewState,
    pub(crate) copied_code_block: CopiedCodeBlockState,
    pub(crate) global_settings_state: GlobalSettingsState,
    pub(crate) project_settings_state: ProjectSettingsState,
    dev_poll_abort: Option<tokio::task::AbortHandle>,
    run_stream_abort: Option<tokio::task::AbortHandle>,
    run_activity_poll_abort: Option<tokio::task::AbortHandle>,
    gardener_poll_abort: Option<tokio::task::AbortHandle>,

    pub(crate) dashboard_state: Option<DashboardState>,
    active_stream_connected: bool,
    pub(crate) active_status_error: Option<(ProfileConnectionStatus, String)>,

    pub(crate) route: NavRoute,
    route_history: RouteHistory,
    pub(crate) theme_preference: ThemePreference,
    pub(crate) selected_theme_id: Option<String>,
    pub(crate) ui_scale_percent: u16,
    pub(crate) minimize_to_tray: bool,
    pub(crate) always_show_tray_icon: bool,
    pub(crate) native_notifications_enabled: bool,
    window_hidden_to_tray: bool,
    allow_close_quit: bool,
    last_menu_state: Option<AppMenuState>,
    notification_tracker: NativeNotificationTracker,
    tray_controller: TrayController,
    pub(crate) webview_preview: WebViewPreviewController,
    pub(crate) focus_handle: FocusHandle,
    needs_root_focus: bool,
    sidebar_collapsed: bool,
    pub(crate) switcher_open: bool,
    pub(crate) more_menu_open: bool,
    pub(crate) context_menu: ContextMenuState,
    compat_modal_open: bool,
    dismissed_compat_keys: HashSet<String>,
    pub(crate) update_state: AppUpdateState,
    dismissed_update_tag: Option<String>,

    modal: Option<ProfileModalState>,
    pub(crate) onboard_modal: Option<OnboardModalState>,
    pub(crate) next_modal_id: u64,
    url_input: Entity<InputState>,
    name_input: Entity<InputState>,
    board_reply_input: Entity<TextareaState>,
    pub(crate) blocked_reply_input: Entity<TextareaState>,
    pub(crate) blocked_steer_input: Entity<TextareaState>,
    pub(crate) blocked_switch_note_input: Entity<TextareaState>,
    pub(crate) board_override_input: Entity<TextareaState>,
    chat_composer_input: Entity<TextareaState>,
    pub(crate) chat_rename_input: Entity<InputState>,
    pub(crate) global_chat_composer_input: Entity<TextareaState>,
    pub(crate) global_chat_rename_input: Entity<InputState>,
    pub(crate) global_chat_archive_search_input: Entity<InputState>,
    pub(crate) chat_search_input: Entity<InputState>,
    pub(crate) chat_memory_input: Entity<TextareaState>,
    pub(crate) chat_fts_search_input: Entity<InputState>,
    pub(crate) chat_btw_input: Entity<TextareaState>,
    pub(crate) image_viewer_text_input: Entity<TextareaState>,
    image_viewer_text_input_sync: PendingInputSync,
    palette_input: Entity<InputState>,
    pub(crate) tickets_search_input: Entity<InputState>,
    dev_port_input: Entity<InputState>,
    pub(crate) routine_inputs: RoutineInputs,
    pub(crate) gardener_dismiss_input: Entity<InputState>,
    monitoring_log_search_input: Entity<InputState>,
    monitoring_mark_label_input: Entity<InputState>,
    monitoring_history_scope_search_input: Entity<InputState>,
    pub(crate) monitoring_history_date_from_input: Entity<InputState>,
    pub(crate) monitoring_history_date_to_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ImageViewerNavigationGuardOutcome {
    blocked: bool,
    dropped_text_draft: bool,
}

fn try_guard_unsaved_image_viewer_modal(
    modal: Option<&mut ImageViewerModal>,
) -> ImageViewerNavigationGuardOutcome {
    let Some(modal) = modal else {
        return ImageViewerNavigationGuardOutcome {
            blocked: false,
            dropped_text_draft: false,
        };
    };
    if !modal.has_unsaved_edits() {
        return ImageViewerNavigationGuardOutcome {
            blocked: false,
            dropped_text_draft: false,
        };
    }
    let had_text_draft = modal.text_draft.is_some();
    let _ = modal.request_close();
    let dropped_text_draft = had_text_draft && modal.text_draft.is_none();
    ImageViewerNavigationGuardOutcome {
        blocked: true,
        dropped_text_draft,
    }
}

impl Drop for DesktopShell {
    fn drop(&mut self) {
        self.model_eval_state.abort_poll();
        self.office_state.abort_anim();
        if let Some(handle) = self.dev_poll_abort.take() {
            handle.abort();
        }
        if let Some(handle) = self.run_stream_abort.take() {
            handle.abort();
        }
        if let Some(handle) = self.run_activity_poll_abort.take() {
            handle.abort();
        }
        if let Some(handle) = self.gardener_poll_abort.take() {
            handle.abort();
        }
        let hub = self.inbox_hub.clone();
        let session = self.active_session.clone();
        self.runtime.spawn(async move {
            hub.shutdown().await;
            session.shutdown().await;
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LiveRunMissingTargetAction {
    Clear,
    WaitForStreamFinish,
    FinalizeAndAbort,
}

pub(crate) fn route_polls_run_activity(route: &NavRoute) -> bool {
    matches!(
        route,
        NavRoute::Board { .. }
            | NavRoute::Project {
                tab: ProjectTab::Board | ProjectTab::Milestones,
                ..
            }
            | NavRoute::Milestones { .. }
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct SelectedBlockedTicketFingerprint {
    pub ticket_stage: Option<String>,
    pub ticket_reply: Option<String>,
    pub run_id: Option<i64>,
    pub run_state: Option<String>,
    pub run_terminal: Option<String>,
    pub run_block_reason: Option<String>,
    pub run_ws_status: Option<String>,
    pub run_updated_at: Option<String>,
}

pub(crate) fn selected_blocked_ticket_fingerprint(
    dashboard: Option<&DashboardState>,
    gid: &str,
) -> SelectedBlockedTicketFingerprint {
    let Some(d) = dashboard else {
        return SelectedBlockedTicketFingerprint::default();
    };
    let ticket = d.tickets.iter().find(|t| t.gid == gid);
    let run = d.runs.iter().filter(|r| r.ticket_gid == gid).max_by_key(|r| r.id);
    SelectedBlockedTicketFingerprint {
        ticket_stage: ticket.map(|t| t.stage.clone()),
        ticket_reply: ticket.and_then(|t| t.reply.clone()),
        run_id: run.map(|r| r.id),
        run_state: run.and_then(|r| r.state.clone()),
        run_terminal: run.and_then(|r| r.terminal.clone()),
        run_block_reason: run.and_then(|r| r.block_reason.clone()),
        run_ws_status: run.and_then(|r| r.ws_status.clone()),
        run_updated_at: run.map(|r| r.updated_at.clone()),
    }
}

pub(crate) fn plan_live_run_missing_target(
    in_blocked_scope: bool,
    stream_active: bool,
    live_run: Option<&tp_core::RunStreamState>,
    latest_run_id: Option<i64>,
) -> LiveRunMissingTargetAction {
    if !in_blocked_scope {
        return LiveRunMissingTargetAction::Clear;
    }
    if stream_active
        && live_run.is_some_and(|s| s.running && latest_run_id == Some(s.run_id))
    {
        return LiveRunMissingTargetAction::WaitForStreamFinish;
    }
    LiveRunMissingTargetAction::FinalizeAndAbort
}

impl DesktopShell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime"),
        );
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("reqwest client");

        let store =
            Arc::new(ProfileStore::open_native().unwrap_or_else(|_| ProfileStore::in_memory()));
        let ui_scale_percent = store.ui_scale_percent();
        let selected_theme_id = store.theme_id();
        let theme_preference = ThemePreference::from_theme_id(selected_theme_id.as_deref());
        let minimize_to_tray = store.minimize_to_tray();
        let always_show_tray_icon = store.always_show_tray_icon();
        let native_notifications_enabled = store.native_notifications_enabled();
        apply_tp_theme(theme_preference, ui_scale_percent, Some(window), cx);
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let active_profile = store.active_profile();
        let active_profile_id = active_profile.as_ref().map(|p| p.id.clone());
        let inputs = build_profile_inputs(&store);

        let inbox_hub = Arc::new(MultiInboxHub::with_http_client(
            inputs.clone(),
            http.clone(),
        ));
        let active_session = Arc::new(ActiveProfileSession::with_http_client(http.clone()));
        let initial_snapshot = runtime.block_on(inbox_hub.snapshot());

        let (event_tx, mut event_rx) = mpsc::unbounded_channel::<ShellAsyncEvent>();

        // Forward MultiInboxHub updates to the GPUI shell loop.
        {
            let mut rx = inbox_hub.subscribe();
            let tx = event_tx.clone();
            runtime.spawn(async move {
                while rx.changed().await.is_ok() {
                    let snap = rx.borrow().clone();
                    if tx.send(ShellAsyncEvent::InboxSnapshot(snap)).is_err() {
                        break;
                    }
                }
            });
        }

        // Forward ActiveProfileSession events to the GPUI shell loop.
        {
            let mut rx = active_session.subscribe();
            let tx = event_tx.clone();
            runtime.spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            if tx.send(ShellAsyncEvent::ActiveStream(ev)).is_err() {
                                break;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
        }

        // Serialize active profile switches on a single Tokio worker, coalescing rapid clicks.
        let (switch_tx, mut switch_rx) =
            mpsc::unbounded_channel::<Option<MultiInboxProfileInput>>();
        {
            let session = active_session.clone();
            runtime.spawn(async move {
                while let Some(mut target) = switch_rx.recv().await {
                    while let Ok(newer) = switch_rx.try_recv() {
                        target = newer;
                    }
                    session.switch_profile(target).await;
                }
            });
        }

        // Serialize MultiInboxHub profile syncs on a single Tokio worker, coalescing rapid updates.
        let (sync_tx, mut sync_rx) = mpsc::unbounded_channel::<Vec<MultiInboxProfileInput>>();
        {
            let hub = inbox_hub.clone();
            runtime.spawn(async move {
                while let Some(mut next_inputs) = sync_rx.recv().await {
                    while let Ok(newer) = sync_rx.try_recv() {
                        next_inputs = newer;
                    }
                    hub.sync_profiles(next_inputs).await;
                }
            });
        }

        // Queue initial active profile switch synchronously before any UI interaction,
        // and start background multi-inbox SSE streams.
        {
            let active_input = active_profile_id
                .as_deref()
                .and_then(|id| inputs.iter().find(|i| i.profile.id == id))
                .cloned();
            let _ = switch_tx.send(active_input);
            let hub = inbox_hub.clone();
            runtime.spawn(async move {
                hub.start_streams().await;
            });
        }

        // Pump async events on GPUI's foreground executor.
        cx.spawn_in(window, async move |this, cx| {
            while let Some(ev) = event_rx.recv().await {
                let res = this.update_in(cx, |shell, window, cx| {
                    shell.handle_async_event(ev, window, cx);
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        // Forward OS notification click responses to deep-link navigation.
        {
            let tx = event_tx.clone();
            cx.on_system_notification_response(move |response, _cx| {
                let _ = tx.send(ShellAsyncEvent::NativeNotificationClicked(
                    response.tag.to_string(),
                ));
            });
        }

        // Intercept window close to keep resident in tray/menu bar when enabled.
        {
            let entity = cx.entity().downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                entity
                    .update(cx, |shell, cx| shell.close_or_hide_main_window(window, cx))
                    .unwrap_or_else(|_| apply_window_close_policy(true, false, window, cx))
            });
        }

        let mut notification_tracker = NativeNotificationTracker::new();
        let _ = notification_tracker.ingest_snapshot(&initial_snapshot, false);
        let initial_tray_visible =
            effective_tray_visible(always_show_tray_icon, minimize_to_tray, false);
        let initial_badge = summarize_tray_badge(&initial_snapshot);
        let mut tray_controller = TrayController::new(initial_tray_visible, event_tx.clone());
        tray_controller.update_badge(&initial_badge);
        let initial_profiles = store.profiles();
        let initial_menu = build_tray_menu_model(
            None,
            &initial_badge,
            &[],
            &[],
            &initial_profiles,
            active_profile_id.as_deref(),
        );
        tray_controller.update_menu(&initial_menu);

        let url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://tp.example.com 또는 http://127.0.0.1:43032")
                .context_menu(false)
        });
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("예: 회사 서버 / 맥미니")
                .context_menu(false)
        });
        let board_reply_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("에이전트에게 답장을 입력하세요… (Enter 전송)")
                .submit_on_enter(true)
                .context_menu(false)
        });
        let blocked_reply_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("에이전트에게 답장…")
                .submit_on_enter(false)
                .context_menu(false)
        });
        let blocked_steer_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("작업 중인 에이전트에게 추가 지시 보내기…")
                .submit_on_enter(false)
                .context_menu(false)
        });
        let blocked_switch_note_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("새 에이전트에게 전달할 인계 메모 (선택)…")
                .submit_on_enter(false)
                .context_menu(false)
        });
        let board_override_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("예외 승인 / 검사 무시 사유를 입력하세요…")
                .submit_on_enter(false)
                .context_menu(false)
        });
        let chat_composer_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(format!(
                    "메시지를 입력하세요… (Enter / {} 전송, /btw <질문> 임시 패널)",
                    crate::ui::send_shortcut_label()
                ))
                .submit_on_enter(true)
                .context_menu(false)
        });
        let chat_rename_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("대화 제목을 입력하세요")
                .context_menu(false)
        });
        let global_chat_composer_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(format!(
                    "모든 프로젝트에 대해 질문하거나 새 프로젝트 초안을 요청하세요… (Enter / {} 전송)",
                    crate::ui::send_shortcut_label()
                ))
                .submit_on_enter(true)
                .context_menu(false)
        });
        let global_chat_rename_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("대화 제목")
                .context_menu(false)
        });
        let chat_search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("아카이브 제목 · 내용 필터")
                .context_menu(false)
        });
        let global_chat_archive_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("아카이브 제목 · 내용 필터"));
        let chat_memory_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("프로젝트의 핵심 결정사항, 아키텍처, 자주 참고할 규칙을 입력하세요 (최대 4,000자)…")
                .submit_on_enter(false)
                .context_menu(false)
        });
        let chat_fts_search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("메인 타임라인 및 이전 대화 아카이브에서 검색…")
                .context_menu(false)
        });
        let chat_btw_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(format!(
                    "/btw 질문을 입력하세요… (Enter / {} 전송)",
                    crate::ui::send_shortcut_label()
                ))
                .submit_on_enter(true)
                .context_menu(false)
        });
        let image_viewer_text_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("텍스트 입력…")
                .submit_on_enter(true)
                .context_menu(false)
        });
        let palette_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("화면, 프로젝트, 티켓(키·제목), 마일스톤, 서버 프로필 검색…")
                .context_menu(false)
        });
        let tickets_search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("티켓 키 / 제목 검색…")
                .context_menu(false)
        });
        let dev_port_input = cx.new(|cx| InputState::new(window, cx).placeholder("포트"));
        let routine_inputs = RoutineInputs::new(window, cx);
        let gardener_dismiss_input = create_gardener_dismiss_input(window, cx);
        let monitoring_log_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("이벤트 메시지·티켓·종류 검색…"));
        let monitoring_mark_label_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("예: brief에 screenshot 사용법 추가")
        });
        let monitoring_history_scope_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("대상 범위 검색…"));
        let monitoring_history_date_from_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("YYYY-MM-DD"));
        let monitoring_history_date_to_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("YYYY-MM-DD"));

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe_window_bounds(window, |this, window, cx| {
            if let Some(open) = this.context_menu.open.as_ref()
                && open.opened_viewport != window.viewport_size()
            {
                this.close_context_menu(cx);
            }
        }));
        subscriptions.push(cx.subscribe(
            &palette_input,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.palette_state.query = entity.read(cx).value().to_string();
                    this.palette_state.selected_index = 0;
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &tickets_search_input,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.tickets_state.filter.query = entity.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &monitoring_log_search_input,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.monitoring_state.event_search = entity.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &monitoring_history_scope_search_input,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.monitoring_state.history_scope_search =
                        entity.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &monitoring_history_date_from_input,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let val = entity.read(cx).value().to_string();
                    if !val.trim().is_empty() {
                        this.monitoring_state.history_date_range = tp_core::HistoryDateRange::All;
                    }
                    this.monitoring_state.history_date_from = val;
                    this.monitoring_state.history_page = 0;
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &monitoring_history_date_to_input,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let val = entity.read(cx).value().to_string();
                    if !val.trim().is_empty() {
                        this.monitoring_state.history_date_range = tp_core::HistoryDateRange::All;
                    }
                    this.monitoring_state.history_date_to = val;
                    this.monitoring_state.history_page = 0;
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &chat_search_input,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.chat_state.conversation_search_query =
                        entity.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &chat_memory_input,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && this.chat_state.memory_modal.loaded
                    && !this.chat_state.memory_modal.input_sync.should_ignore_change()
                {
                    this.chat_state.memory_modal.content = entity.read(cx).value().to_string();
                    this.chat_state.memory_modal.notice = None;
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &chat_fts_search_input,
            window,
            |this, entity, ev: &InputEvent, _window, cx| match ev {
                InputEvent::Change => {
                    this.chat_state.search_modal.query = entity.read(cx).value().to_string();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.submit_chat_fts_search(cx);
                }
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &chat_btw_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary, shift } = ev
                    && (*secondary || !*shift)
                {
                    this.submit_btw_composer(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &image_viewer_text_input,
            window,
            |this, entity, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    if this.image_viewer_text_input_sync.should_ignore_change() {
                        return;
                    }
                    let text = entity.read(cx).value().to_string();
                    this.update_active_image_viewer_text_draft(text, cx);
                }
                InputEvent::PressEnter { secondary, shift } if *secondary || !*shift => {
                    this.commit_active_image_viewer_text_draft(window, cx);
                }
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &chat_rename_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.submit_chat_rename(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &global_chat_composer_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary, shift } = ev
                    && (*secondary || !*shift)
                {
                    this.submit_global_chat_composer(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &global_chat_rename_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.commit_global_chat_rename(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &global_chat_archive_search_input,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.global_chat_state.archive_search_query =
                        entity.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(
            cx.subscribe(&url_input, |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = entity.read(cx).value().to_string();
                    if let Some(modal) = this.modal.as_mut() {
                        modal.on_url_changed(&text);
                        cx.notify();
                    }
                }
            }),
        );
        subscriptions.push(
            cx.subscribe(&name_input, |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = entity.read(cx).value().to_string();
                    if let Some(modal) = this.modal.as_mut() {
                        modal.on_name_changed(&text);
                        cx.notify();
                    }
                }
            }),
        );
        subscriptions.push(cx.subscribe_in(
            &board_reply_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary, shift } = ev
                    && (*secondary || !*shift)
                    && let Some(gid) = this.board_state.replying_ticket_gid.clone()
                {
                    this.submit_board_reply(&gid, window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &chat_composer_input,
            window,
            |this, entity, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { secondary, shift } if *secondary || !*shift => {
                    this.submit_chat_composer(window, cx);
                }
                InputEvent::Change
                    if !this.chat_state.composer_sync.should_ignore_change() =>
                {
                    let value = entity.read(cx).value().to_string();
                    this.save_active_chat_draft_text(value);
                }
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe(&dev_port_input, |this, entity, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change)
                && let Some(gid) = this.milestones_state.active_dev_port_gid.clone()
            {
                let digits: String = entity
                    .read(cx)
                    .value()
                    .chars()
                    .filter(char::is_ascii_digit)
                    .collect();
                this.milestones_state
                    .dev_panels
                    .entry(gid)
                    .or_default()
                    .alt_port_text = digits;
                cx.notify();
            }
        }));
        subscriptions.push(cx.subscribe_in(
            &routine_inputs.builder_chat,
            window,
            |this, entity, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary, shift } = ev
                    && (*secondary || !*shift)
                {
                    let text = entity.read(cx).value().trim().to_string();
                    if !text.is_empty() {
                        this.send_routine_builder_message_text(text, window, cx);
                    }
                }
            },
        ));
        for sched_input in [&routine_inputs.interval, &routine_inputs.time, &routine_inputs.timezone] {
            subscriptions.push(cx.subscribe(sched_input, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        for cron_input in [
            &routine_inputs.cron_min,
            &routine_inputs.cron_hour,
            &routine_inputs.cron_dom,
            &routine_inputs.cron_mon,
            &routine_inputs.cron_dow,
        ] {
            subscriptions.push(cx.subscribe_in(
                cron_input,
                window,
                |this, entity, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::Change) {
                        let raw = entity.read(cx).value().to_string();
                        let tokens: Vec<&str> = raw.split_whitespace().collect();
                        if tokens.len() == 5 {
                            this.routine_inputs.set_cron_expr(&tokens.join(" "), window, cx);
                        }
                        cx.notify();
                    }
                },
            ));
        }
        let global_settings_state = GlobalSettingsState::new(window, cx);
        let project_settings_state = ProjectSettingsState::new(window, cx);
        for ent in global_settings_state.inputs.global_input_entities() {
            subscriptions.push(cx.subscribe(ent, |_this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        for ent in global_settings_state.inputs.textarea_entities() {
            subscriptions.push(cx.subscribe(ent, |_this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        for ent in project_settings_state.inputs.input_entities() {
            subscriptions.push(cx.subscribe(ent, |_this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        for ent in project_settings_state.inputs.textarea_entities() {
            subscriptions.push(cx.subscribe(ent, |_this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        subscriptions.push(cx.observe_window_appearance(window, |this, window, cx| {
            if this.active_custom_theme().is_none()
                && this.theme_preference == ThemePreference::System
            {
                apply_tp_theme(
                    ThemePreference::System,
                    this.ui_scale_percent,
                    Some(window),
                    cx,
                );
                cx.notify();
            }
        }));
        subscriptions.push(cx.observe_window_activation(window, |this, window, _cx| {
            if window.is_window_active() && this.window_hidden_to_tray {
                this.window_hidden_to_tray = false;
                this.sync_tray_visibility();
            }
        }));
        subscriptions.push(cx.on_focus_lost(window, |this, window, cx| {
            window.focus(&this.focus_handle, cx);
        }));

        let mut shell = Self {
            runtime,
            http,
            store,
            inbox_hub,
            active_session,
            switch_tx,
            sync_tx,
            event_tx,
            active_profile_id,
            cached_profile_inputs: inputs,
            inbox_snapshot: initial_snapshot,
            inbox_state: InboxViewState::default(),
            board_state: BoardViewState::default(),
            tickets_state: TicketsViewState::default(),
            blocked_state: BlockedViewState::default(),
            palette_state: CommandPaletteState::default(),
            usage_state: UsageCardState::default(),
            chat_state: ChatViewState::default(),
            global_chat_state: GlobalChatViewState::default(),
            milestones_state: MilestonesViewState::default(),
            release_state: ReleaseViewState::default(),
            automations_state: AutomationsViewState::default(),
            gardener_state: GardenerViewState::default(),
            monitoring_state: MonitoringViewState::new(),
            model_eval_state: ModelEvalViewState::new(),
            office_state: OfficeViewState::default(),
            help_state: HelpViewState::default(),
            copied_code_block: CopiedCodeBlockState::default(),
            global_settings_state,
            project_settings_state,
            dev_poll_abort: None,
            run_stream_abort: None,
            run_activity_poll_abort: None,
            gardener_poll_abort: None,
            dashboard_state: None,
            active_stream_connected: false,
            active_status_error: None,
            route: NavRoute::Inbox,
            route_history: RouteHistory::default(),
            theme_preference,
            selected_theme_id,
            ui_scale_percent,
            minimize_to_tray,
            always_show_tray_icon,
            native_notifications_enabled,
            window_hidden_to_tray: false,
            allow_close_quit: false,
            last_menu_state: None,
            notification_tracker,
            tray_controller,
            webview_preview: WebViewPreviewController::new(),
            focus_handle,
            needs_root_focus: true,
            sidebar_collapsed: false,
            switcher_open: false,
            more_menu_open: false,
            context_menu: ContextMenuState::default(),
            compat_modal_open: false,
            dismissed_compat_keys: HashSet::new(),
            update_state: AppUpdateState::new(),
            dismissed_update_tag: None,
            modal: None,
            onboard_modal: None,
            next_modal_id: 0,
            url_input,
            name_input,
            board_reply_input,
            blocked_reply_input,
            blocked_steer_input,
            blocked_switch_note_input,
            board_override_input,
            chat_composer_input,
            chat_rename_input,
            global_chat_composer_input,
            global_chat_rename_input,
            global_chat_archive_search_input,
            chat_search_input,
            chat_memory_input,
            chat_fts_search_input,
            chat_btw_input,
            image_viewer_text_input,
            image_viewer_text_input_sync: PendingInputSync::default(),
            palette_input,
            tickets_search_input,
            dev_port_input,
            routine_inputs,
            gardener_dismiss_input,
            monitoring_log_search_input,
            monitoring_mark_label_input,
            monitoring_history_scope_search_input,
            monitoring_history_date_from_input,
            monitoring_history_date_to_input,
            _subscriptions: subscriptions,
        };
        if let Some(active_id) = shell.active_profile_id.as_deref() {
            let needs_direct_meta = shell
                .cached_profile_inputs
                .iter()
                .find(|i| i.profile.id == active_id)
                .is_some_and(|i| !tp_core::is_profile_subscribable(&i.profile, i.has_token()));
            if needs_direct_meta {
                shell.refresh_active_profile_meta();
            }
            shell.load_projects(None, None, false, cx);
            shell.load_agent_usage(cx);
            shell.fetch_gardener_overview_data(cx);
            shell.load_server_themes(cx);
        }
        shell.check_for_app_update(cx);
        shell.sync_app_menus(cx);
        shell
    }

    pub(crate) fn sync_app_menus(&mut self, cx: &App) {
        let next = AppMenuState::from_shell(self);
        if self.last_menu_state.as_ref() != Some(&next) {
            install_app_menus(&next, cx);
            self.last_menu_state = Some(next);
        }
    }

    pub(crate) fn quit_app(&mut self, cx: &mut Context<Self>) {
        self.allow_close_quit = true;
        cx.quit();
    }

    pub(crate) fn close_or_hide_main_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if should_keep_in_tray_on_close(
            self.allow_close_quit,
            self.minimize_to_tray,
            TrayController::is_supported(),
        ) {
            self.window_hidden_to_tray = true;
            self.sync_tray_visibility();
        }
        apply_window_close_policy(self.allow_close_quit, self.minimize_to_tray, window, cx)
    }

    pub(crate) fn close_webview_preview(&self, cx: &mut App) {
        self.webview_preview.close(cx);
    }

    pub(crate) fn profile_inputs(&self) -> &[MultiInboxProfileInput] {
        &self.cached_profile_inputs
    }

    fn refresh_cached_profile_inputs(&mut self) {
        let prev_tokens: std::collections::HashMap<String, Option<String>> = self
            .cached_profile_inputs
            .iter()
            .map(|i| (i.profile.id.clone(), i.token.clone()))
            .collect();
        self.cached_profile_inputs = self
            .store
            .profiles()
            .into_iter()
            .map(|profile| {
                let token = match self.store.token(&profile.id) {
                    Ok(t) => t,
                    Err(_) => prev_tokens.get(&profile.id).cloned().flatten(),
                };
                MultiInboxProfileInput::new(profile, token)
            })
            .collect();
        self.sync_tray_menu();
    }

    pub(crate) fn active_profile(&self) -> Option<ServerProfile> {
        self.active_profile_id
            .as_deref()
            .and_then(|id| self.store.get(id))
            .or_else(|| self.store.active_profile())
    }

    fn handle_async_event(
        &mut self,
        ev: ShellAsyncEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            ShellAsyncEvent::InboxSnapshot(snap) => {
                let pending = self
                    .notification_tracker
                    .ingest_snapshot(&snap, self.native_notifications_enabled);
                for item in pending {
                    cx.show_system_notification(SystemNotification {
                        tag: item.tag.into(),
                        title: item.title.into(),
                        body: item.body.into(),
                        actions: Vec::new(),
                    });
                }
                let tray_summary = summarize_tray_badge(&snap);
                self.tray_controller.update_badge(&tray_summary);
                self.inbox_snapshot = snap;
                self.sync_tray_menu();
                cx.notify();
            }
            ShellAsyncEvent::ClearCopiedCodeBlock(generation) => {
                if self.copied_code_block.clear_if_generation(generation) {
                    cx.notify();
                }
            }
            ShellAsyncEvent::ClearImageViewerCopyFeedback { target, generation } => {
                if let Some(modal) = self.image_viewer_slot_mut(target).as_mut()
                    && modal.clear_copy_if_generation(generation)
                {
                    cx.notify();
                }
            }
            ShellAsyncEvent::TrayAction(action) => match action {
                TrayAction::Open => {
                    self.activate_main_window(window, cx);
                }
                TrayAction::ToggleWindow => {
                    let should_activate = self.window_hidden_to_tray
                        || (cfg!(target_os = "macos") && !window.is_window_active());
                    if should_activate {
                        self.activate_main_window(window, cx);
                    } else {
                        self.hide_main_window(window, cx);
                    }
                }
                TrayAction::Navigate(target) => {
                    self.activate_main_window(window, cx);
                    if self.guard_unsaved_image_viewer_navigation(window, cx) {
                        return;
                    }
                    match target {
                        TrayRouteTarget::GlobalChat => self.set_route(
                            DirectNavRoute::GlobalChat {
                                conversation_id: None,
                            },
                            cx,
                        ),
                        TrayRouteTarget::Inbox => self.set_route(DirectNavRoute::Inbox, cx),
                        TrayRouteTarget::Board => self.set_route(
                            DirectNavRoute::Board {
                                ticket_key: None,
                                ticket_gid: None,
                                project_id: None,
                            },
                            cx,
                        ),
                        TrayRouteTarget::Blocked => self.open_blocked_ticket(None, None, cx),
                        TrayRouteTarget::Milestones => self.set_route(
                            DirectNavRoute::Milestones {
                                milestone_gid: None,
                            },
                            cx,
                        ),
                        TrayRouteTarget::Release => self.set_route(DirectNavRoute::Release, cx),
                        TrayRouteTarget::Office => self.open_office(cx),
                        TrayRouteTarget::Settings => self.open_settings(cx),
                    }
                }
                TrayAction::OpenProject(project_id) => {
                    self.activate_main_window(window, cx);
                    if self.guard_unsaved_image_viewer_navigation(window, cx) {
                        return;
                    }
                    self.open_project(project_id, ProjectTab::Chat, None, cx);
                }
                TrayAction::SwitchProfile(profile_id) => {
                    if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                        && self.guard_unsaved_image_viewer_navigation(window, cx)
                    {
                        self.activate_main_window(window, cx);
                        self.tray_controller.force_refresh_menu();
                        return;
                    }
                    self.select_profile(&profile_id, window, cx);
                    if !self.sync_tray_menu() {
                        // Clicking an already-checked CheckMenuItem toggles its native checkmark;
                        // force-reapply the menu so the active profile stays checked.
                        self.tray_controller.force_refresh_menu();
                    }
                }
                TrayAction::RefreshNow => {
                    self.refresh_scoped_inbox(cx);
                    self.refresh_board_state(cx);
                    if self.active_profile_id.is_some() {
                        self.load_projects(None, None, false, cx);
                    }
                }
                TrayAction::CheckUpdate => {
                    self.activate_main_window(window, cx);
                    if self.guard_unsaved_image_viewer_navigation(window, cx) {
                        return;
                    }
                    self.open_global_settings_section(GlobalSettingsSection::Advanced, cx);
                    self.check_for_app_update(cx);
                }
                TrayAction::Quit => {
                    self.allow_close_quit = true;
                    cx.quit();
                }
            },
            ShellAsyncEvent::NativeNotificationClicked(tag) => {
                self.activate_main_window(window, cx);
                if self.guard_unsaved_image_viewer_navigation(window, cx) {
                    return;
                }
                if let Some(target) = self.notification_tracker.resolve_click_target(&tag) {
                    self.open_inbox_item(target, window, cx);
                }
            }
            ShellAsyncEvent::ActiveStream(stream_ev) => {
                if !self
                    .active_session
                    .is_current_generation(stream_ev.generation())
                {
                    return;
                }
                match stream_ev {
                    ActiveProfileStreamEvent::Switched { .. } => {}
                    ActiveProfileStreamEvent::MetaUpdated {
                        profile_id, probe, ..
                    } => {
                        if apply_active_profile_meta_probe(
                            &self.store,
                            self.active_profile_id.as_deref(),
                            &profile_id,
                            None,
                            probe,
                        ) {
                            self.refresh_cached_profile_inputs();
                            self.sync_hub_profiles();
                            self.sync_app_menus(cx);
                        }
                    }
                    ActiveProfileStreamEvent::StateUpdated { state, .. } => {
                        let selected_blocked_gid = blocked_scope_of_route(&self.route)
                            .and_then(|_| self.blocked_state.selected_gid.clone());
                        let prev_blocked_fp = selected_blocked_gid.as_deref().map(|gid| {
                            selected_blocked_ticket_fingerprint(self.dashboard_state.as_ref(), gid)
                        });
                        self.dashboard_state = Some(*state);
                        self.active_status_error = None;
                        self.sync_dev_server_poll();
                        self.sync_run_activity_poll();
                        self.sync_blocked_run_stream(cx);
                        if let (Some(gid), Some(prev_fp)) =
                            (selected_blocked_gid.as_deref(), prev_blocked_fp)
                        {
                            let next_fp = selected_blocked_ticket_fingerprint(
                                self.dashboard_state.as_ref(),
                                gid,
                            );
                            if next_fp != prev_fp {
                                self.reload_selected_blocked_history(cx);
                            }
                        }
                        self.sync_tray_menu();
                        if self
                            .usage_state
                            .should_refresh(self.active_profile_id.as_deref())
                        {
                            self.load_agent_usage(cx);
                        }
                        if self
                            .gardener_state
                            .should_auto_fetch_overview(std::time::Instant::now())
                        {
                            self.fetch_gardener_overview_data(cx);
                        }
                    }
                    ActiveProfileStreamEvent::StreamConnected { connected, .. } => {
                        self.active_stream_connected = connected;
                    }
                    ActiveProfileStreamEvent::TopicsUpdated { topics, .. } => {
                        if topics.iter().any(|t| t == "monitoring") {
                            self.fetch_gardener_overview_data(cx);
                            if matches!(self.route, NavRoute::Gardener) {
                                self.fetch_gardener_runs_list(cx);
                                if let Some(run_id) = self.gardener_state.selected_run_log_id {
                                    self.open_gardener_run_log(run_id, cx);
                                }
                                if self.gardener_state.tab == GardenerTab::Findings {
                                    self.fetch_gardener_findings_list(cx);
                                }
                            } else if let NavRoute::Monitoring(sec) = self.route {
                                match sec {
                                    MonitoringSection::ModelEval => {
                                        if self.model_eval_state.mode == ModelEvalMode::Live {
                                            self.fetch_model_eval_live(cx);
                                        } else {
                                            self.fetch_model_eval_runs(cx);
                                            if let Some(run_id) =
                                                self.model_eval_state.active_run_id()
                                            {
                                                self.fetch_model_eval_run_detail(run_id, cx);
                                            }
                                        }
                                    }
                                    MonitoringSection::Reviews => {
                                        self.fetch_monitoring_reviews(cx);
                                    }
                                    MonitoringSection::Dispatch
                                    | MonitoringSection::Deploy
                                    | MonitoringSection::Cleanup
                                    | MonitoringSection::Log => {
                                        self.fetch_monitoring_log_data(cx);
                                    }
                                    MonitoringSection::SettingsHistory => {
                                        self.fetch_config_history_data(cx);
                                    }
                                    _ => {}
                                }
                            } else if matches!(self.route, NavRoute::Office) {
                                self.fetch_office_automations(cx);
                            }
                        }
                        if topics.iter().any(|t| t == "automations")
                            && matches!(self.route, NavRoute::Automations)
                        {
                            self.refresh_current_automation_view(cx);
                        }
                        if topics.iter().any(|t| t == "chat" || t == "projects") {
                            self.load_projects(None, None, false, cx);
                            if matches!(
                                self.route,
                                NavRoute::Project {
                                    tab: ProjectTab::Chat,
                                    ..
                                }
                            ) {
                                self.refresh_chat_on_topic_update(cx);
                            }
                        }
                        if topics.iter().any(|t| t == "chat")
                            && matches!(self.route, NavRoute::GlobalChat { .. })
                        {
                            self.refresh_global_chat_on_topic_update(cx);
                        }
                    }
                    ActiveProfileStreamEvent::Unauthorized { message, .. } => {
                        self.active_stream_connected = false;
                        self.active_status_error =
                            Some((ProfileConnectionStatus::Unauthorized, message));
                    }
                    ActiveProfileStreamEvent::Offline { message, .. } => {
                        self.active_stream_connected = false;
                        self.active_status_error =
                            Some((ProfileConnectionStatus::Offline, message));
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::InboxBatchReadDone { error } => {
                self.inbox_state.busy = false;
                self.inbox_state.confirm_read_all = false;
                self.inbox_state.action_error = error;
                self.refresh_scoped_inbox(cx);
                if self.active_profile_id.is_some() {
                    self.load_projects(None, None, false, cx);
                }
                cx.notify();
            }
            ShellAsyncEvent::TargetReadDone { profile_id } => {
                if self.active_profile_id.as_deref() == Some(profile_id.as_str()) {
                    self.load_projects(None, None, false, cx);
                }
                let hub = self.inbox_hub.clone();
                self.runtime.spawn(async move {
                    hub.refresh_profile(&profile_id).await;
                });
            }
            ShellAsyncEvent::DevicePollDone {
                base_url,
                pending_id,
                result,
            } => {
                if let Some(modal) = self.modal.as_mut()
                    && let DeviceFlowState::Waiting {
                        device,
                        base_url: waiting_url,
                        ..
                    } = &modal.device
                    && device.id == pending_id
                    && waiting_url == &base_url
                {
                    modal.poll_abort = None;
                    match result {
                        Ok((login, Some(token))) => {
                            modal.device = DeviceFlowState::Idle;
                            modal.token = token;
                            modal.token_url = base_url;
                            modal.token_modified = true;
                            modal.token_load_error = None;
                            modal.login = Some(login);
                            modal.save_error = None;
                        }
                        Ok((_, None)) => {
                            modal.device = DeviceFlowState::Error(
                                "이 서버가 원격 토큰 발급(return_token)을 지원하지 않아요. 서버를 최신 버전으로 업데이트하세요."
                                    .to_string(),
                            );
                        }
                        Err(msg) => {
                            modal.device = DeviceFlowState::Error(msg);
                        }
                    }
                    cx.notify();
                }
            }
            ShellAsyncEvent::BoardActionDone {
                profile_id,
                ticket_gid,
                notice,
                error,
                state,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                if let Some(gid) = ticket_gid {
                    if self.board_state.busy_ticket_gid.as_deref() == Some(gid.as_str()) {
                        self.board_state.busy_ticket_gid = None;
                    }
                    self.board_state.busy_ticket_gids.remove(&gid);
                    if matches!(
                        &self.board_state.confirm_action,
                        Some(
                            crate::board_view::BoardConfirmAction::Approve(g)
                                | crate::board_view::BoardConfirmAction::Drop(g)
                        ) if g == &gid
                    ) {
                        self.board_state.confirm_action = None;
                    }
                    if self.board_state.repo_picker_ticket_gid.as_deref() == Some(gid.as_str()) {
                        self.board_state.repo_picker_ticket_gid = None;
                    }
                    if error.is_none()
                        && self.board_state.replying_ticket_gid.as_deref() == Some(gid.as_str())
                    {
                        self.board_state.replying_ticket_gid = None;
                    }
                } else {
                    self.board_state.refreshing = false;
                }
                let on_tickets = matches!(
                    self.route,
                    NavRoute::Tickets
                        | NavRoute::Project {
                            tab: ProjectTab::Tickets,
                            ..
                        }
                );
                if on_tickets {
                    if let Some(err) = error {
                        self.tickets_state.action_error = Some(err);
                        self.tickets_state.action_notice = None;
                    } else {
                        self.tickets_state.action_error = None;
                        if notice.is_some() {
                            self.tickets_state.action_notice = notice;
                        }
                    }
                } else if let Some(err) = error {
                    self.board_state.action_error = Some(err);
                    self.board_state.action_notice = None;
                } else {
                    self.board_state.action_error = None;
                    if notice.is_some() {
                        self.board_state.action_notice = notice;
                    }
                }
                if let Some(next_state) = state {
                    self.dashboard_state = Some(*next_state);
                    self.sync_tray_menu();
                    self.sync_run_activity_poll();
                    self.sync_blocked_run_stream(cx);
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatProjectsLoaded {
                profile_id,
                req_seq,
                result,
            } => {
                let route_chat_target = match &self.route {
                    NavRoute::Project {
                        project_id,
                        tab: ProjectTab::Chat,
                        conversation_id,
                    } => Some((project_id.as_str(), conversation_id.as_deref())),
                    _ => None,
                };
                let action = self.chat_state.resolve_projects_loaded(
                    self.active_profile_id.as_deref(),
                    &profile_id,
                    req_seq,
                    route_chat_target,
                    result,
                );
                match action {
                    ProjectsLoadedAction::Ignore => return,
                    ProjectsLoadedAction::None => {}
                    ProjectsLoadedAction::ClearSelection => {
                        self.sync_active_chat_draft_state(cx);
                        self.sync_pending_chat_composer(window, cx);
                    }
                    ProjectsLoadedAction::SelectProject {
                        project_id,
                        target_conversation_id,
                    } => {
                        self.select_chat_project(project_id, target_conversation_id, cx);
                        self.sync_pending_chat_composer(window, cx);
                    }
                }
                if self.blocked_state.selected_gid.is_some()
                    && self.blocked_state.selected_project_id.is_none()
                    && self.resolve_selected_blocked_project_id().is_some()
                {
                    self.reload_selected_blocked_history(cx);
                }
                self.sync_tray_menu();
                cx.notify();
            }
            ShellAsyncEvent::ChatConversationsLoaded {
                profile_id,
                project_id,
                req_seq,
                result,
            } => {
                let on_project_chat = matches!(
                    &self.route,
                    NavRoute::Project {
                        project_id: pid,
                        tab: ProjectTab::Chat,
                        ..
                    } if pid == &project_id
                );
                let action = self.chat_state.resolve_conversations_loaded(
                    self.active_profile_id.as_deref(),
                    &profile_id,
                    &project_id,
                    req_seq,
                    on_project_chat,
                    result,
                );
                match action {
                    ConversationsLoadedAction::Ignore => return,
                    ConversationsLoadedAction::None => {}
                    ConversationsLoadedAction::ClearConversation => {
                        self.sync_active_chat_draft_state(cx);
                        self.sync_pending_chat_composer(window, cx);
                    }
                    ConversationsLoadedAction::SelectConversation(cid) => {
                        self.select_chat_conversation(cid, cx);
                        self.sync_pending_chat_composer(window, cx);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatThreadLoaded {
                profile_id,
                conversation_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.chat_state.selected_conversation_id.as_deref()
                        != Some(conversation_id.as_str())
                {
                    return;
                }
                self.chat_state.thread_loading = false;
                match result {
                    Ok(thread) => {
                        self.chat_state.thread_error = None;
                        let readable_msg_id = latest_readable_assistant_message_id(&thread);
                        let turn_role = active_turn_role(&thread);
                        let busy_turn = thread.busy.as_ref().and_then(|b| b.turn);
                        let is_busy = thread.busy.is_some();
                        let was_busy = self.chat_state.live_turn.is_some();
                        let busy_snapshot = thread.busy.clone();
                        if let Some(live) = self.chat_state.live_turn.as_mut() {
                            live.apply_busy_snapshot(busy_snapshot.as_ref(), Some(turn_role));
                        }
                        let merged = merge_latest_thread(self.chat_state.thread.as_ref(), thread);
                        let merged_len = merged.messages.len();
                        let merged_messages = merged.messages.clone();
                        self.chat_state.thread = Some(merged);
                        let (offset_y, max_offset_y) = self.chat_state.timeline_scroll_metrics();
                        let scroll_action = self.chat_state.scroll_tracker.on_thread_loaded(
                            &conversation_id,
                            merged_len,
                            is_busy,
                            offset_y,
                            max_offset_y,
                        );
                        self.chat_state.apply_timeline_scroll_action(scroll_action);
                        // Pre-fetch image attachment bytes and SVG inline previews
                        for msg in &merged_messages {
                            for att in &msg.attachments {
                                if att.image && !self.chat_state.cached_images.contains_key(&att.url)
                                {
                                    self.fetch_chat_image_attachment(
                                        att.url.clone(),
                                        att.name.clone(),
                                        att.content_type.clone(),
                                        cx,
                                    );
                                } else if !att.image
                                    && html_artifact_kind(att) == Some(HtmlArtifactKind::Svg)
                                    && !self.chat_state.cached_svg_previews.contains_key(&att.url)
                                {
                                    self.fetch_chat_svg_preview(att.url.clone(), att.size, cx);
                                }
                            }
                        }
                        if matches!(
                            self.route,
                            NavRoute::Project {
                                tab: ProjectTab::Chat,
                                ..
                            }
                        ) && let Some(upto) = readable_msg_id
                        {
                            self.mark_active_chat_read(&conversation_id, upto);
                        }
                        let existing_conn =
                            self.chat_state.live_turn.as_ref().map(|l| l.connection);
                        match plan_chat_thread_sync(
                            is_busy,
                            self.chat_state.stream_abort.is_some(),
                            existing_conn,
                            self.active_profile_supports_fetch_sse(),
                        ) {
                            ChatThreadSyncAction::ClearLiveTurn => {
                                self.chat_state.abort_stream();
                                self.chat_state.live_turn = None;
                                if was_busy
                                    && let Some(pid) = self.chat_state.selected_project_id.clone()
                                {
                                    self.load_chat_conversations(pid, None, cx);
                                }
                            }
                            ChatThreadSyncAction::KeepActiveStream => {}
                            ChatThreadSyncAction::StartStream { delay_ms } => {
                                let initial =
                                    self.chat_state.live_turn.clone().unwrap_or_else(|| {
                                        ChatLiveTurn::from_busy(
                                            busy_snapshot.as_ref(),
                                            Some(turn_role),
                                        )
                                    });
                                self.start_chat_stream(
                                    conversation_id,
                                    busy_turn,
                                    initial,
                                    delay_ms,
                                    cx,
                                );
                            }
                            ChatThreadSyncAction::ScheduleFallbackPoll { delay_ms } => {
                                let live = self.chat_state.live_turn.get_or_insert_with(|| {
                                    ChatLiveTurn::from_busy(busy_snapshot.as_ref(), Some(turn_role))
                                });
                                live.connection = ChatStreamConnection::Fallback;
                                self.schedule_chat_fallback_poll(conversation_id, delay_ms);
                            }
                        }
                    }
                    Err(err) => {
                        self.chat_state.thread_error = Some(err);
                        if self.chat_state.stream_abort.is_none()
                            && self
                                .chat_state
                                .live_turn
                                .as_ref()
                                .is_some_and(|l| l.connection == ChatStreamConnection::Fallback)
                        {
                            self.schedule_chat_fallback_poll(
                                conversation_id,
                                CHAT_FALLBACK_POLL_DELAY_MS,
                            );
                        }
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatOlderMessagesLoaded {
                profile_id,
                conversation_id,
                req_seq,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.chat_state.selected_conversation_id.as_deref()
                        != Some(conversation_id.as_str())
                    || !self.chat_state.load_older_req.is_current(req_seq)
                {
                    return;
                }
                self.chat_state.loading_older = false;
                match result {
                    Ok(older) => {
                        self.chat_state.load_older_error = None;
                        let (offset_y, max_offset_y) = self.chat_state.timeline_scroll_metrics();
                        let mut new_attachments = Vec::new();
                        if let Some(thread) = self.chat_state.thread.as_mut() {
                            let older_attachments: Vec<_> = older
                                .messages
                                .iter()
                                .flat_map(|m| m.attachments.iter().cloned())
                                .collect();
                            let added = merge_older_thread_page(thread, older);
                            if added > 0 {
                                new_attachments = older_attachments;
                                self.chat_state.scroll_tracker.on_older_prepended(
                                    offset_y,
                                    max_offset_y,
                                    thread.messages.len(),
                                );
                            }
                        }
                        for att in new_attachments {
                            if att.image && !self.chat_state.cached_images.contains_key(&att.url) {
                                self.fetch_chat_image_attachment(
                                    att.url,
                                    att.name,
                                    att.content_type,
                                    cx,
                                );
                            } else if !att.image
                                && html_artifact_kind(&att) == Some(HtmlArtifactKind::Svg)
                                && !self.chat_state.cached_svg_previews.contains_key(&att.url)
                            {
                                self.fetch_chat_svg_preview(att.url, att.size, cx);
                            }
                        }
                    }
                    Err(err) => {
                        self.chat_state.load_older_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatSendDone {
                profile_id,
                conversation_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                let is_active_conversation = self.chat_state.selected_conversation_id.as_deref()
                    == Some(conversation_id.as_str());
                match result {
                    Ok(turn) => {
                        if is_active_conversation {
                            self.chat_state.send_error = None;
                            let scroll_action = self.chat_state.scroll_tracker.on_message_sent();
                            self.chat_state.apply_timeline_scroll_action(scroll_action);
                            self.load_chat_thread(conversation_id.clone(), cx);
                            let mut initial = ChatLiveTurn::from_busy(None, Some("assistant"));
                            initial.turn = (turn > 0).then_some(turn);
                            if self.active_profile_supports_fetch_sse() {
                                self.start_chat_stream(
                                    conversation_id,
                                    (turn > 0).then_some(turn),
                                    initial,
                                    0,
                                    cx,
                                );
                            } else {
                                initial.connection = ChatStreamConnection::Fallback;
                                self.chat_state.abort_stream();
                                self.chat_state.live_turn = Some(initial);
                                self.schedule_chat_fallback_poll(
                                    conversation_id,
                                    CHAT_FALLBACK_POLL_DELAY_MS,
                                );
                            }
                        }
                        if let Some(pid) = self.chat_state.selected_project_id.clone() {
                            self.load_chat_conversations(pid, None, cx);
                        }
                    }
                    Err(err) => {
                        if is_active_conversation {
                            self.chat_state.send_error = Some(err);
                        }
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatAgentUpdated {
                profile_id,
                conversation_id,
                req_seq,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !self.chat_state.agent_req.is_current(req_seq)
                {
                    return;
                }
                self.chat_state.agent_updating = false;
                match result {
                    Ok(updated) => {
                        self.chat_state.agent_error = None;
                        self.chat_state.apply_conversation_agent_updated(&updated);
                    }
                    Err(err) => {
                        if self.chat_state.active_target_conversation_id()
                            == Some(conversation_id.as_str())
                        {
                            self.chat_state.agent_error = Some(err);
                        }
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatStopDone {
                profile_id,
                conversation_id,
                error,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.chat_state.stopping = false;
                if self.chat_state.selected_conversation_id.as_deref()
                    != Some(conversation_id.as_str())
                {
                    cx.notify();
                    return;
                }
                if let Some(err) = error {
                    self.chat_state.send_error = Some(err);
                } else {
                    self.chat_state.abort_stream();
                    self.chat_state.live_turn = None;
                    self.load_chat_thread(conversation_id, cx);
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatStreamEventReceived {
                seq,
                conversation_id,
                event,
            } => {
                if !self.chat_state.stream.is_current(seq)
                    || self.chat_state.selected_conversation_id.as_deref()
                        != Some(conversation_id.as_str())
                {
                    return;
                }
                match event {
                    ChatStreamEvent::Done(done) => {
                        self.chat_state.abort_stream();
                        self.chat_state.live_turn = None;
                        if let Some(thread) = self.chat_state.thread.as_mut() {
                            apply_done_to_thread(thread, &done);
                        }
                        let msg_count = self
                            .chat_state
                            .thread
                            .as_ref()
                            .map_or(0, |t| t.messages.len());
                        let (offset_y, max_offset_y) = self.chat_state.timeline_scroll_metrics();
                        let scroll_action = self
                            .chat_state
                            .scroll_tracker
                            .on_stream_done(msg_count, offset_y, max_offset_y);
                        self.chat_state.apply_timeline_scroll_action(scroll_action);
                        self.load_chat_thread(conversation_id, cx);
                        if let Some(pid) = self.chat_state.selected_project_id.clone() {
                            self.load_chat_conversations(pid, None, cx);
                        }
                    }
                    other => {
                        let changed = {
                            let live = self.chat_state.live_turn.get_or_insert_with(|| {
                                ChatLiveTurn::from_busy(None, Some("assistant"))
                            });
                            live.apply_event(&other)
                        };
                        if changed {
                            let (offset_y, max_offset_y) =
                                self.chat_state.timeline_scroll_metrics();
                            let scroll_action = self
                                .chat_state
                                .scroll_tracker
                                .on_stream_update(offset_y, max_offset_y);
                            self.chat_state.apply_timeline_scroll_action(scroll_action);
                        }
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatStreamDisconnected {
                seq,
                conversation_id,
            } => {
                if !self.chat_state.stream.is_current(seq)
                    || self.chat_state.selected_conversation_id.as_deref()
                        != Some(conversation_id.as_str())
                {
                    return;
                }
                self.chat_state.stream_abort = None;
                if let Some(live) = self.chat_state.live_turn.as_mut() {
                    live.record_disconnect();
                }
                self.load_chat_thread(conversation_id, cx);
                cx.notify();
            }
            ShellAsyncEvent::ChatMainLoaded {
                profile_id,
                project_id,
                req_seq,
                target_conversation_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.chat_state.selected_project_id.as_deref() != Some(project_id.as_str())
                    || !self.chat_state.main_req.is_current(req_seq)
                {
                    return;
                }
                match result {
                    Ok(conv) => {
                        let main_id = conv.id.clone();
                        self.chat_state.main_conversation_id = Some(main_id.clone());
                        let on_project_chat = matches!(
                            &self.route,
                            NavRoute::Project {
                                project_id: pid,
                                tab: ProjectTab::Chat,
                                ..
                            } if pid == &project_id
                        );
                        let should_select_main = on_project_chat
                            && target_conversation_id.is_none()
                            && self.chat_state.pending_conversation_target.is_none()
                            && (self.chat_state.selected_conversation_id.is_none()
                                || self.chat_state.selected_conversation_id.as_deref()
                                    == Some(main_id.as_str()));
                        if should_select_main
                            && (self.chat_state.selected_conversation_id.as_deref()
                                != Some(main_id.as_str())
                                || self.chat_state.thread.is_none())
                        {
                            self.select_chat_conversation(main_id, cx);
                            self.sync_pending_chat_composer(window, cx);
                        }
                    }
                    Err(err) => {
                        if self.chat_state.thread.is_none() {
                            self.chat_state.thread_error = Some(err);
                        }
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatResetDone {
                profile_id,
                project_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.chat_state.resetting = false;
                if self.chat_state.selected_project_id.as_deref() != Some(project_id.as_str()) {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(res) => {
                        self.chat_state.send_error = None;
                        self.chat_state.clarify_ui.reset();
                        self.chat_state.main_conversation_id = Some(res.id.clone());
                        self.chat_state.reset_notice =
                            Some("새 주제로 전환했어요. 다음 메시지부터 새 세션으로 이어집니다.".to_string());
                        if self.chat_state.selected_conversation_id.as_deref()
                            == Some(res.id.as_str())
                        {
                            self.load_chat_thread(res.id, cx);
                        } else {
                            self.select_chat_conversation(res.id, cx);
                            self.sync_pending_chat_composer(window, cx);
                        }
                    }
                    Err(err) => {
                        self.chat_state.send_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatMemoryLoaded {
                profile_id,
                project_id,
                req_seq,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !self.chat_state.memory_modal.open
                    || self.chat_state.memory_modal.project_id.as_deref()
                        != Some(project_id.as_str())
                    || !self.chat_state.memory_modal.req.is_current(req_seq)
                {
                    return;
                }
                self.chat_state.memory_modal.loading = false;
                match result {
                    Ok(mem) => {
                        self.chat_state.memory_modal.loaded = true;
                        self.chat_state.memory_modal.error = None;
                        self.chat_state.memory_modal.content = mem.content;
                        self.chat_state.memory_modal.max_length = mem.max_length;
                        self.chat_state.memory_modal.updated_at = mem.updated_at;
                        self.chat_state.memory_modal.updated_by = mem.updated_by;
                        self.chat_state.memory_modal.input_sync.mark_pending();
                        self.sync_pending_chat_memory_input(window, cx);
                    }
                    Err(err) => {
                        self.chat_state.memory_modal.loaded = false;
                        self.chat_state.memory_modal.error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatMemorySaved {
                profile_id,
                project_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.chat_state.memory_modal.project_id.as_deref()
                        != Some(project_id.as_str())
                {
                    return;
                }
                self.chat_state.memory_modal.saving = false;
                match result {
                    Ok(saved) => {
                        self.chat_state.memory_modal.error = None;
                        self.chat_state.memory_modal.content = saved.content;
                        self.chat_state.memory_modal.max_length = saved.max_length;
                        self.chat_state.memory_modal.updated_at = saved.updated_at;
                        self.chat_state.memory_modal.updated_by = saved.updated_by;
                        self.chat_state.memory_modal.notice =
                            Some("프로젝트 메모리를 저장했어요.".to_string());
                        self.chat_state.memory_modal.input_sync.mark_pending();
                        self.sync_pending_chat_memory_input(window, cx);
                    }
                    Err(err) => {
                        self.chat_state.memory_modal.error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatFtsSearchLoaded {
                profile_id,
                project_id,
                req_seq,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.chat_state.search_modal.project_id.as_deref()
                        != Some(project_id.as_str())
                    || !self.chat_state.search_modal.req.is_current(req_seq)
                {
                    return;
                }
                self.chat_state.search_modal.loading = false;
                self.chat_state.search_modal.searched = true;
                match result {
                    Ok(resp) => {
                        self.chat_state.search_modal.error = None;
                        self.chat_state.search_modal.results = resp.results;
                    }
                    Err(err) => {
                        self.chat_state.search_modal.error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatBtwSendDone {
                profile_id,
                project_id,
                session_seq,
                optimistic_id,
                client,
                result,
            } => {
                let is_current = self.active_profile_id.as_deref() == Some(profile_id.as_str())
                    && self.chat_state.btw.open
                    && self.chat_state.btw.project_id.as_deref() == Some(project_id.as_str())
                    && self.chat_state.btw.session.is_current(session_seq);
                if !is_current {
                    if let Ok(res) = result {
                        let orphan_tid = res.thread_id;
                        self.runtime.spawn(async move {
                            let _ = client.delete_btw(&orphan_tid).await;
                        });
                    }
                    return;
                }
                self.chat_state.btw.sending = false;
                match result {
                    Ok(res) => {
                        self.chat_state.btw.error = None;
                        self.chat_state.btw.thread_id = Some(res.thread_id.clone());
                        if !res.mode.trim().is_empty() {
                            self.chat_state.btw.mode = Some(res.mode);
                        }
                        let initial = ChatLiveTurn {
                            turn: Some(res.message_id),
                            role: Some("assistant".to_string()),
                            connection: ChatStreamConnection::Connecting,
                            ..ChatLiveTurn::default()
                        };
                        self.start_btw_stream(
                            res.thread_id,
                            Some(res.message_id),
                            initial,
                            cx,
                        );
                    }
                    Err(err) => {
                        self.chat_state
                            .btw
                            .messages
                            .retain(|m| m.id != optimistic_id);
                        self.chat_state.btw.error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatBtwStreamEventReceived {
                seq,
                thread_id,
                event,
            } => {
                if !self.chat_state.btw.stream.is_current(seq)
                    || self.chat_state.btw.thread_id.as_deref() != Some(thread_id.as_str())
                {
                    return;
                }
                match event {
                    ChatBtwStreamEvent::Ready(ref ready) => {
                        if !ready.mode.trim().is_empty() {
                            self.chat_state.btw.mode = Some(ready.mode.clone());
                        }
                        if !ready.messages.is_empty() {
                            self.chat_state.btw.messages = ready.messages.clone();
                        }
                        if ready.running {
                            let live = self
                                .chat_state
                                .btw
                                .live_turn
                                .get_or_insert_with(ChatLiveTurn::default);
                            live.apply_btw_event(&event);
                        } else {
                            self.chat_state.btw.live_turn = None;
                        }
                        self.chat_state.btw.scroll_handle.scroll_to_bottom();
                    }
                    ChatBtwStreamEvent::Done(done) => {
                        self.chat_state.btw.abort_stream();
                        self.chat_state.btw.live_turn = None;
                        self.chat_state.btw.stopping = false;
                        if !done.messages.is_empty() {
                            self.chat_state.btw.messages = done.messages;
                        } else if let Some(msg) = done.message {
                            if let Some(existing) = self
                                .chat_state
                                .btw
                                .messages
                                .iter_mut()
                                .find(|m| m.id == msg.id)
                            {
                                *existing = msg;
                            } else {
                                self.chat_state.btw.messages.push(msg);
                            }
                        }
                        self.chat_state.btw.scroll_handle.scroll_to_bottom();
                    }
                    other => {
                        if let Some(live) = self.chat_state.btw.live_turn.as_mut()
                            && live.apply_btw_event(&other)
                        {
                            self.chat_state.btw.scroll_handle.scroll_to_bottom();
                        }
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatBtwStreamDisconnected { seq, thread_id } => {
                if !self.chat_state.btw.stream.is_current(seq)
                    || self.chat_state.btw.thread_id.as_deref() != Some(thread_id.as_str())
                {
                    return;
                }
                let had_live = self.chat_state.btw.live_turn.is_some();
                self.chat_state.btw.stream_abort = None;
                self.chat_state.btw.live_turn = None;
                self.chat_state.btw.stopping = false;
                if had_live && self.chat_state.btw.error.is_none() {
                    self.chat_state.btw.error = Some(
                        "임시 대화 스트림 연결이 끊어졌어요. 다시 시도해 주세요.".to_string(),
                    );
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatBtwStopDone {
                profile_id,
                thread_id,
                error,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.chat_state.btw.thread_id.as_deref() != Some(thread_id.as_str())
                {
                    return;
                }
                self.chat_state.btw.stopping = false;
                if let Some(err) = error {
                    self.chat_state.btw.error = Some(err);
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatBtwPromoteDone {
                profile_id,
                project_id,
                session_seq,
                message_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                let same_btw_session = self.chat_state.btw.project_id.as_deref()
                    == Some(project_id.as_str())
                    && self.chat_state.btw.session.is_current(session_seq);
                if same_btw_session {
                    self.chat_state.btw.promoting_message_id = None;
                }
                match result {
                    Ok(promoted) => {
                        if same_btw_session {
                            self.chat_state.btw.error = None;
                            self.chat_state.btw.promoted_message_ids.insert(message_id);
                            self.chat_state.btw.notice = Some(if promoted.truncated {
                                "프로젝트 메모리에 반영했어요 (4,000자 한도에 맞춰 일부 생략됨)."
                                    .to_string()
                            } else {
                                "프로젝트 메모리에 반영했어요.".to_string()
                            });
                        }
                        if self.chat_state.memory_modal.open
                            && !self.chat_state.memory_modal.loading
                            && self.chat_state.memory_modal.project_id.as_deref()
                                == Some(project_id.as_str())
                        {
                            self.chat_state.memory_modal.loaded = true;
                            self.chat_state.memory_modal.error = None;
                            self.chat_state.memory_modal.content = promoted.content;
                            self.chat_state.memory_modal.max_length = promoted.max_length;
                            self.chat_state.memory_modal.updated_at = promoted.updated_at;
                            self.chat_state.memory_modal.updated_by = promoted.updated_by;
                            self.chat_state.memory_modal.input_sync.mark_pending();
                            self.sync_pending_chat_memory_input(window, cx);
                        }
                    }
                    Err(err) => {
                        if same_btw_session {
                            self.chat_state.btw.error = Some(err);
                        }
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::AppUpdateCheckDone { result } => {
                self.update_state.phase = AppUpdatePhase::Idle;
                self.update_state.last_checked_at = Some(chrono::Utc::now().to_rfc3339());
                match result {
                    Ok(check) => {
                        self.update_state.error = None;
                        self.update_state.update_available = check.update_available;
                        self.update_state.latest = check.latest;
                    }
                    Err(err) => {
                        self.update_state.error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::AppUpdateDownloadProgress(progress) => {
                if self.update_state.phase == AppUpdatePhase::Downloading {
                    self.update_state.progress = Some(progress);
                    cx.notify();
                }
            }
            ShellAsyncEvent::AppUpdateReadyToInstall { result } => match result {
                Ok(downloaded) => {
                    self.update_state.phase = AppUpdatePhase::Installing;
                    cx.notify();
                    let platform = self.update_state.platform;
                    let tx = self.event_tx.clone();
                    self.runtime.spawn_blocking(move || {
                        let res = apply_downloaded_update(platform, &downloaded)
                            .map(|_| ())
                            .map_err(|e| e.to_string());
                        let _ = tx.send(ShellAsyncEvent::AppUpdateInstallDone { result: res });
                    });
                }
                Err(err) => {
                    self.update_state.phase = AppUpdatePhase::Idle;
                    self.update_state.progress = None;
                    self.update_state.error = Some(err);
                    cx.notify();
                }
            },
            ShellAsyncEvent::AppUpdateInstallDone { result } => match result {
                Ok(()) => {
                    self.update_state.phase = AppUpdatePhase::Restarting;
                    self.update_state.error = None;
                    self.allow_close_quit = true;
                    cx.notify();
                    cx.quit();
                }
                Err(err) => {
                    self.update_state.phase = AppUpdatePhase::Idle;
                    self.update_state.progress = None;
                    self.update_state.error = Some(err);
                    cx.notify();
                }
            },
            ShellAsyncEvent::MilestoneDoneFinished {
                profile_id,
                parent_gid,
                cancel,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                if self.milestones_state.done_busy_gid.as_deref() == Some(parent_gid.as_str()) {
                    self.milestones_state.done_busy_gid = None;
                }
                self.milestones_state.confirming_done_gid = None;
                match result {
                    Ok(next_state) => {
                        self.milestones_state.other_subtasks_modal = None;
                        self.milestones_state.action_error = None;
                        self.milestones_state.action_notice = Some(if cancel {
                            "마일스톤 작업 완료를 취소했어요.".to_string()
                        } else {
                            "마일스톤 작업 완료를 기록했어요. 곧 마일스톤 PR이 열려요.".to_string()
                        });
                        if let Some(st) = next_state {
                            self.dashboard_state = Some(*st);
                            self.sync_tray_menu();
                        }
                    }
                    Err(CoreError::OtherSubtasksInProgress {
                        message,
                        count,
                        subtasks,
                    }) => {
                        let milestone_name = self
                            .dashboard_state
                            .as_ref()
                            .and_then(|d| find_milestone(d, &parent_gid))
                            .map(|m| m.name)
                            .unwrap_or_else(|| parent_gid.clone());
                        self.milestones_state.other_subtasks_modal =
                            Some(OtherSubtasksConflictModal {
                                parent_gid,
                                milestone_name,
                                message,
                                count,
                                subtasks,
                            });
                    }
                    Err(err) => {
                        self.milestones_state.other_subtasks_modal = None;
                        self.milestones_state.action_error = Some(err.to_string());
                        self.milestones_state.action_notice = None;
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::DevCheckDone {
                profile_id,
                gid,
                result,
                state,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                if let Some(st) = state {
                    self.dashboard_state = Some(*st);
                    self.sync_tray_menu();
                }
                if self.milestones_state.active_dev_port_gid.as_deref() == Some(gid.as_str()) {
                    self.milestones_state.active_dev_port_gid = None;
                }
                let panel = self
                    .milestones_state
                    .dev_panels
                    .entry(gid.clone())
                    .or_default();
                panel.busy = None;
                match result {
                    Ok(check) => {
                        panel.error = None;
                        panel.confirming_kill = false;
                        if check.running.is_some() {
                            panel.check = None;
                        } else {
                            let default_free = check
                                .free
                                .unwrap_or_else(|| check.port.saturating_add(1));
                            panel.alt_port_text = default_free.to_string();
                            panel.check = Some(check);
                        }
                    }
                    Err(err) => {
                        panel.error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::DevStartDone {
                profile_id,
                gid,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                let panel = self
                    .milestones_state
                    .dev_panels
                    .entry(gid.clone())
                    .or_default();
                panel.busy = None;
                panel.confirming_kill = false;
                match result {
                    Ok(next_state) => {
                        panel.error = None;
                        panel.check = None;
                        if self.milestones_state.active_dev_port_gid.as_deref()
                            == Some(gid.as_str())
                        {
                            self.milestones_state.active_dev_port_gid = None;
                        }
                        if let Some(st) = next_state {
                            self.dashboard_state = Some(*st);
                            self.sync_tray_menu();
                        }
                        self.sync_dev_server_poll();
                    }
                    Err(CoreError::PortConflict { message, conflict }) => {
                        if self.milestones_state.active_dev_port_gid.as_deref()
                            == Some(gid.as_str())
                        {
                            self.milestones_state.active_dev_port_gid = None;
                        }
                        panel.error = Some(message);
                        panel.alt_port_text = conflict.free.to_string();
                        if let Some(check) = panel.check.as_mut() {
                            check.port = conflict.port;
                            check.busy = conflict.busy;
                            check.free = Some(conflict.free);
                            check.ours = false;
                        }
                    }
                    Err(err) => {
                        panel.error = Some(err.to_string());
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::DevStopDone {
                profile_id,
                gid,
                error,
                state,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                if let Some(panel) = self.milestones_state.dev_panels.get_mut(&gid) {
                    panel.busy = None;
                    panel.error = error;
                }
                if let Some(st) = state {
                    self.dashboard_state = Some(*st);
                    self.sync_tray_menu();
                }
                self.sync_dev_server_poll();
                cx.notify();
            }
            ShellAsyncEvent::DevPollState { profile_id, state } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.dashboard_state = Some(*state);
                self.sync_dev_server_poll();
                self.sync_tray_menu();
                cx.notify();
            }
            ShellAsyncEvent::OfficeAnimTick => {
                if !matches!(self.route, NavRoute::Office) {
                    self.office_state.abort_anim();
                    return;
                }
                self.office_state.advance_anim_frame();
                cx.notify();
            }
            ShellAsyncEvent::ReleaseActionDone {
                profile_id,
                notice,
                error,
                state,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.release_state.busy = false;
                self.release_state.confirm_action = None;
                if let Some(err) = error {
                    self.release_state.action_error = Some(err);
                    self.release_state.action_notice = None;
                } else {
                    self.release_state.action_error = None;
                    if notice.is_some() {
                        self.release_state.action_notice = notice;
                    }
                }
                if let Some(st) = state {
                    self.dashboard_state = Some(*st);
                    self.sync_tray_menu();
                }
                cx.notify();
            }
            ShellAsyncEvent::UsageLoaded {
                profile_id,
                req_seq,
                result,
            } => {
                let updated = if self.store.get(&profile_id).is_some() {
                    self.usage_state
                        .finish_load(profile_id.clone(), req_seq, result)
                } else {
                    self.usage_state.remove_profile(&profile_id);
                    false
                };
                if updated && self.active_profile_id.as_deref() == Some(profile_id.as_str()) {
                    cx.notify();
                }
            }
            ShellAsyncEvent::TicketHistoryLoaded {
                profile_id,
                req_seq,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !self.blocked_state.history_req.is_current(req_seq)
                {
                    return;
                }
                self.blocked_state.loading = false;
                match result {
                    Ok(detail) => {
                        self.blocked_state.error = None;
                        self.blocked_state.history = Some(parse_ticket_history(&detail));
                    }
                    Err(err) => {
                        self.blocked_state.error = Some(err);
                    }
                }
                self.sync_blocked_run_stream(cx);
                cx.notify();
            }
            ShellAsyncEvent::RunStreamEventReceived {
                profile_id,
                req_seq,
                event,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !self.blocked_state.live_run_req.is_current(req_seq)
                {
                    return;
                }
                let is_done = matches!(event, tp_core::RunStreamEvent::Done(_));
                if let Some(live) = self.blocked_state.live_run.as_mut() {
                    live.apply_event(event);
                }
                if is_done {
                    if let Some(handle) = self.run_stream_abort.take() {
                        handle.abort();
                    }
                    self.reload_selected_blocked_history(cx);
                }
                cx.notify();
            }
            ShellAsyncEvent::RunStreamConnectionChanged {
                profile_id,
                req_seq,
                connection,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !self.blocked_state.live_run_req.is_current(req_seq)
                {
                    return;
                }
                if connection == tp_core::RunStreamConnection::Closed {
                    let was_active = self.run_stream_abort.take().is_some();
                    if let Some(live) = self.blocked_state.live_run.as_mut() {
                        live.connection = connection;
                        live.running = false;
                    }
                    if was_active {
                        self.reload_selected_blocked_history(cx);
                    }
                } else if let Some(live) = self.blocked_state.live_run.as_mut() {
                    live.connection = connection;
                }
                cx.notify();
            }
            ShellAsyncEvent::RunsActivityLoaded {
                profile_id,
                activities,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.board_state.run_activities = activities;
                cx.notify();
            }
            ShellAsyncEvent::BlockedActionDone {
                profile_id,
                req_seq,
                notice,
                error,
                state,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                let is_current = self.blocked_state.action_req.is_current(req_seq);
                if let Some(st) = state {
                    self.dashboard_state = Some(*st);
                    self.sync_tray_menu();
                    self.sync_run_activity_poll();
                    self.sync_blocked_run_stream(cx);
                }
                if !is_current {
                    cx.notify();
                    return;
                }
                self.blocked_state.action_busy = false;
                self.blocked_state.intervention_busy = None;
                self.blocked_state.confirm_drop_gid = None;
                if let Some(err) = error {
                    self.blocked_state.action_error = Some(err);
                    self.blocked_state.action_notice = None;
                } else {
                    self.blocked_state.action_error = None;
                    if notice.is_some() {
                        self.blocked_state.action_notice = notice;
                    }
                }
                self.reload_selected_blocked_history(cx);
                cx.notify();
            }
            ShellAsyncEvent::BoardReviewsLoaded {
                profile_id,
                pr_url,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                if let Some(modal) = self.board_state.review_modal.as_mut()
                    && modal.pr_url == pr_url
                {
                    modal.loading = false;
                    match result {
                        Ok(reviews) => {
                            modal.error = None;
                            modal.reviews = reviews;
                        }
                        Err(err) => {
                            modal.error = Some(err);
                        }
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatRenameDone {
                profile_id,
                conversation_id,
                title,
                error,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.chat_state.rename_busy = false;
                if let Some(err) = error {
                    self.chat_state.send_error = Some(format!("대화 이름 변경 실패: {err}"));
                } else {
                    self.chat_state.renaming_conversation_id = None;
                    for conv in &mut self.chat_state.conversations {
                        if conv.id == conversation_id {
                            conv.title = title.clone();
                        }
                    }
                    if let Some(thread) = self.chat_state.thread.as_mut()
                        && thread.conversation.id == conversation_id
                    {
                        thread.conversation.title = title;
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatDeleteDone {
                profile_id,
                conversation_id,
                error,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.chat_state.delete_busy = false;
                self.chat_state.confirm_delete_conversation_id = None;
                if let Some(err) = error {
                    self.chat_state.send_error = Some(format!("대화 삭제 실패: {err}"));
                } else {
                    if let Some(pid) = self.chat_state.selected_project_id.as_deref() {
                        let deleted_key =
                            ChatDraftKey::conversation(&profile_id, pid, &conversation_id);
                        self.chat_state.drafts.clear(&deleted_key);
                        if self.chat_state.active_draft_key.as_ref() == Some(&deleted_key) {
                            self.chat_state.active_draft_key = None;
                            self.chat_state.draft_attachments.clear();
                            self.chat_state.draft_images.clear();
                            self.chat_state.composer_sync.mark_pending();
                        }
                    }
                    self.chat_state
                        .conversations
                        .retain(|c| c.id != conversation_id);
                    if self.chat_state.selected_conversation_id.as_deref()
                        == Some(conversation_id.as_str())
                    {
                        self.chat_state.abort_stream();
                        self.chat_state.live_turn = None;
                        self.chat_state.thread = None;
                        self.chat_state.loading_older = false;
                        self.chat_state.load_older_error = None;
                        self.chat_state.load_older_req.invalidate();
                        let next_id = self
                            .chat_state
                            .main_conversation_id
                            .clone()
                            .filter(|id| id != &conversation_id)
                            .or_else(|| {
                                self.chat_state
                                    .conversations
                                    .iter()
                                    .find(|c| c.is_main)
                                    .map(|c| c.id.clone())
                            })
                            .or_else(|| {
                                self.chat_state
                                    .conversations
                                    .first()
                                    .map(|c| c.id.clone())
                            });
                        self.chat_state.selected_conversation_id = None;
                        self.chat_state.invalidate_artifact_preview_requests();
                        self.webview_preview.cancel_pending_open();
                        if let Some(next) = next_id {
                            self.select_chat_conversation(next, cx);
                        } else {
                            if let Some(pid) = self.chat_state.selected_project_id.clone() {
                                self.route = NavRoute::Project {
                                    project_id: pid,
                                    tab: ProjectTab::Chat,
                                    conversation_id: None,
                                };
                            }
                            let scroll_action = self.chat_state.scroll_tracker.reset();
                            self.chat_state.apply_timeline_scroll_action(scroll_action);
                            self.sync_active_chat_draft_state(cx);
                        }
                        self.sync_pending_chat_composer(window, cx);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatAttachmentImageLoaded {
                profile_id,
                url,
                name,
                content_type,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                match result {
                    Ok(bytes) => {
                        let fmt = image_format_from_mime_or_name(&content_type, &name);
                        let image = Arc::new(Image::from_bytes(fmt, bytes.clone()));
                        self.chat_state
                            .cached_images
                            .insert(url, CachedAttachmentImage::Ready { image, bytes });
                    }
                    Err(err) => {
                        self.chat_state
                            .cached_images
                            .insert(url, CachedAttachmentImage::Error(err));
                    }
                }
                let (offset_y, max_offset_y) = self.chat_state.timeline_scroll_metrics();
                let scroll_action = self
                    .chat_state
                    .scroll_tracker
                    .on_content_resized(offset_y, max_offset_y);
                self.chat_state.apply_timeline_scroll_action(scroll_action);
                cx.notify();
            }
            ShellAsyncEvent::ChatSvgPreviewLoaded {
                profile_id,
                url,
                source,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                if result.is_ok()
                    && let Some(src) = source
                    && !matches!(
                        self.chat_state.cached_artifacts.get(&url),
                        Some(CachedArtifactSource::Ready(_))
                    )
                {
                    self.chat_state
                        .cached_artifacts
                        .insert(url.clone(), CachedArtifactSource::Ready(src));
                }
                match result {
                    Ok(rasterized) => {
                        let image = Arc::new(Image::from_bytes(
                            ImageFormat::Png,
                            rasterized.png_bytes,
                        ));
                        self.chat_state.cached_svg_previews.insert(
                            url,
                            CachedSvgPreview::Ready {
                                image,
                                width: rasterized.width,
                                height: rasterized.height,
                            },
                        );
                    }
                    Err(err) => {
                        self.chat_state
                            .cached_svg_previews
                            .insert(url, CachedSvgPreview::Fallback(err));
                    }
                }
                let (offset_y, max_offset_y) = self.chat_state.timeline_scroll_metrics();
                let scroll_action = self
                    .chat_state
                    .scroll_tracker
                    .on_content_resized(offset_y, max_offset_y);
                self.chat_state.apply_timeline_scroll_action(scroll_action);
                cx.notify();
            }
            ShellAsyncEvent::ChatArtifactSourceLoaded {
                profile_id,
                url,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                match result {
                    Ok(src) => {
                        self.chat_state
                            .cached_artifacts
                            .insert(url, CachedArtifactSource::Ready(src));
                    }
                    Err(err) => {
                        self.chat_state
                            .cached_artifacts
                            .insert(url, CachedArtifactSource::Error(err));
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatArtifactPreviewContentLoaded {
                profile_id,
                conversation_id,
                req_seq,
                url,
                name,
                kind,
                mode,
                fallback_notice,
                result,
            } => {
                if !self.chat_state.is_artifact_preview_request_current(
                    self.active_profile_id.as_deref(),
                    &profile_id,
                    conversation_id.as_deref(),
                    req_seq,
                ) {
                    return;
                }
                match result {
                    Ok(source) => {
                        if !matches!(
                            self.chat_state.cached_artifacts.get(&url),
                            Some(CachedArtifactSource::Ready(_))
                        ) {
                            self.chat_state
                                .cached_artifacts
                                .insert(url, CachedArtifactSource::Ready(source.clone()));
                        }
                        match mode {
                            ArtifactPreviewMode::InAppWebView => {
                                self.open_loaded_artifact_in_webview(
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
                                self.spawn_artifact_browser_preview_file(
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
                        self.chat_state.finish_artifact_preview_request(req_seq);
                        self.chat_state.send_error = Some(format!("아티팩트 불러오기 실패: {err}"));
                        cx.notify();
                    }
                }
            }
            ShellAsyncEvent::ChatArtifactBrowserPreviewReady {
                profile_id,
                conversation_id,
                req_seq,
                fallback_notice,
                result,
            } => {
                if !self.chat_state.is_artifact_preview_request_current(
                    self.active_profile_id.as_deref(),
                    &profile_id,
                    conversation_id.as_deref(),
                    req_seq,
                ) {
                    return;
                }
                self.chat_state.finish_artifact_preview_request(req_seq);
                match result {
                    Ok(path) => {
                        if let Some(notice) = fallback_notice {
                            self.chat_state.attachment_notice = Some(notice);
                        }
                        cx.open_with_system(&path);
                    }
                    Err(err) => {
                        self.chat_state.send_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatAttachmentNotice {
                profile_id,
                target,
                notice,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                set_attachment_notice_for_target(
                    target,
                    notice,
                    &mut self.chat_state,
                    &mut self.global_chat_state,
                );
                cx.notify();
            }
            ShellAsyncEvent::ChatAttachmentError {
                profile_id,
                target,
                error,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                set_attachment_error_for_target(
                    target,
                    error,
                    &mut self.chat_state,
                    &mut self.global_chat_state,
                );
                cx.notify();
            }
            ShellAsyncEvent::ChatAttachmentExternalOpenReady {
                profile_id,
                target,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                match result {
                    Ok(path) => {
                        cx.open_with_system(&path);
                    }
                    Err(err) => {
                        set_attachment_error_for_target(
                            target,
                            err,
                            &mut self.chat_state,
                            &mut self.global_chat_state,
                        );
                        cx.notify();
                    }
                }
            }
            ShellAsyncEvent::RoutinesLoaded { profile_id, result } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.automations_state.routines_loading = false;
                match result {
                    Ok(resp) => {
                        self.automations_state.routines = resp.routines;
                        self.automations_state.stats = resp.stats;
                        self.automations_state.routines_loaded = true;
                        self.automations_state.routines_error = None;
                    }
                    Err(err) => {
                        self.automations_state.routines_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::RoutineDetailLoaded {
                profile_id,
                routine_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                let matches_sub_view = match &self.automations_state.sub_view {
                    AutomationsSubView::Detail { routine_id: rid } => rid == &routine_id,
                    AutomationsSubView::Builder {
                        routine_id: Some(rid),
                        ..
                    } => rid == &routine_id,
                    _ => false,
                };
                if !matches_sub_view {
                    return;
                }
                self.automations_state.detail_loading = false;
                match result {
                    Ok(resp) => {
                        self.automations_state.detail_routine = Some(resp.routine.clone());
                        self.automations_state.detail_runs = resp.runs;
                        self.automations_state.detail_error = None;
                        if matches!(
                            &self.automations_state.sub_view,
                            AutomationsSubView::Builder {
                                mode: RoutineBuilderMode::Edit,
                                routine_id: Some(rid),
                            } if rid == &routine_id
                        ) && self.automations_state.last_applied_draft.is_none()
                        {
                            let draft = RoutineDraft {
                                name: resp.routine.name.clone(),
                                description: resp.routine.description.clone(),
                                schedule_kind: resp.routine.schedule_kind,
                                schedule_spec: resp.routine.schedule_spec.clone(),
                                timezone: resp.routine.timezone.clone(),
                                project_id: resp.routine.project_id.clone(),
                                repo: resp.routine.repo.clone(),
                                notify_mode: resp.routine.notify_mode,
                                timeout_min: resp.routine.timeout_min,
                                prompt: resp.routine.prompt.clone(),
                                enabled: Some(resp.routine.enabled),
                                agent: resp.routine.agent.clone(),
                            };
                            self.automations_state.last_applied_draft = Some(draft.clone());
                            self.automations_state.pending_hydrate_draft = Some(draft);
                        }
                    }
                    Err(err) => {
                        self.automations_state.detail_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::RoutineRunsLoaded { profile_id, result } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.automations_state.runs_loading = false;
                match result {
                    Ok(resp) => {
                        self.automations_state.runs = resp.runs;
                        self.automations_state.runs_total = resp.total;
                        self.automations_state.runs_error = None;
                    }
                    Err(err) => {
                        self.automations_state.runs_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::RoutineRunDetailLoaded {
                profile_id,
                run_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.automations_state.run_detail_loading = false;
                match result {
                    Ok(resp) => {
                        if matches!(
                            self.automations_state.sub_view,
                            AutomationsSubView::RunDetail { run_id: cur, .. } if cur == run_id
                        ) {
                            self.automations_state.run_detail = Some(resp);
                            self.automations_state.run_detail_error = None;
                        }
                    }
                    Err(err) => {
                        self.automations_state.run_detail_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::RoutineToggleDone {
                profile_id,
                routine_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.automations_state.busy_routine_id = None;
                match result {
                    Ok(rt) => {
                        self.automations_state.action_error = None;
                        self.automations_state.action_notice = Some(format!(
                            "'{}' 자동화를 {} 처리했어요.",
                            rt.name,
                            if rt.enabled { "활성화" } else { "비활성화" }
                        ));
                        if self
                            .automations_state
                            .detail_routine
                            .as_ref()
                            .is_some_and(|d| d.id == routine_id)
                        {
                            self.automations_state.detail_routine = Some(rt);
                        }
                        self.fetch_routines_list(cx);
                    }
                    Err(err) => {
                        self.automations_state.action_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::RoutineDeleteDone {
                profile_id,
                routine_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.automations_state.busy_routine_id = None;
                self.automations_state.confirm_delete_id = None;
                match result {
                    Ok(_) => {
                        self.automations_state.action_error = None;
                        self.automations_state.action_notice =
                            Some("자동화를 삭제했어요.".to_string());
                        if matches!(
                            &self.automations_state.sub_view,
                            AutomationsSubView::Detail { routine_id: rid } if rid == &routine_id
                        ) {
                            self.automations_state.sub_view = AutomationsSubView::List;
                            self.automations_state.detail_routine = None;
                        }
                        self.fetch_routines_list(cx);
                    }
                    Err(err) => {
                        self.automations_state.action_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::RoutineRunNowDone {
                profile_id,
                routine_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.automations_state.busy_routine_id = None;
                match result {
                    Ok(resp) => {
                        self.automations_state.action_error = None;
                        self.automations_state.action_notice = Some(format!(
                            "'{}' 수동 실행(#{})을 시작했어요.",
                            resp.routine.name, resp.run.id
                        ));
                        self.fetch_routines_list(cx);
                        if matches!(
                            &self.automations_state.sub_view,
                            AutomationsSubView::Detail { routine_id: rid } if rid == &routine_id
                        ) {
                            self.fetch_routine_detail_data(routine_id, cx);
                        }
                    }
                    Err(err) => {
                        self.automations_state.action_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::RoutineRunStopDone {
                profile_id,
                run_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.automations_state.run_stopping = false;
                match result {
                    Ok(_) => {
                        self.automations_state.action_error = None;
                        self.automations_state.action_notice =
                            Some(format!("실행 #{run_id} 중지를 요청했어요."));
                        self.fetch_routine_run_detail_data(run_id, cx);
                        self.fetch_routines_list(cx);
                    }
                    Err(err) => {
                        self.automations_state.action_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::RoutineBuilderCreateDone {
                profile_id,
                pending_text,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                match result {
                    Ok(resp) => {
                        let cid = resp.id.clone();
                        self.automations_state.builder_chat_id = Some(cid.clone());
                        self.automations_state.builder_chat = Some(resp.chat);
                        self.automations_state.builder_error = None;
                        if let Some(draft) = resp.draft {
                            // Record the server's initial snapshot as the baseline without clobbering
                            // unsaved form edits; only apply drafts produced by an assistant reply.
                            self.automations_state.last_applied_draft = Some(draft);
                        }
                        if let Some(text) = pending_text {
                            self.dispatch_routine_builder_send(cid, text, cx);
                        } else {
                            self.automations_state.builder_sending = false;
                        }
                    }
                    Err(err) => {
                        self.automations_state.builder_sending = false;
                        self.automations_state.builder_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::RoutineBuilderMessagesLoaded {
                profile_id,
                chat_id,
                poll_seq,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.automations_state.builder_chat_id.as_deref() != Some(chat_id.as_str())
                    || !matches!(self.automations_state.sub_view, AutomationsSubView::Builder { .. })
                {
                    return;
                }
                if let Some(seq) = poll_seq
                    && !self.automations_state.builder_poll_req.is_current(seq)
                {
                    return;
                }
                match result {
                    Ok(resp) => {
                        let still_busy = resp.busy.is_some() || resp.chat.running;
                        self.automations_state.builder_chat = Some(resp.chat);
                        self.automations_state.builder_messages = resp.messages;
                        self.automations_state.builder_busy = resp.busy;
                        if !still_busy {
                            self.automations_state.builder_sending = false;
                        }
                        if let Some(draft) = resp.draft
                            && should_hydrate_builder_draft(
                                &self.automations_state.builder_messages,
                                self.automations_state.last_applied_draft.as_ref(),
                                &draft,
                            )
                        {
                            self.automations_state.last_applied_draft = Some(draft.clone());
                            self.automations_state.pending_hydrate_draft = Some(draft);
                            self.automations_state.builder_notice =
                                Some("AI가 제안한 설정 초안을 폼에 반영했어요.".to_string());
                        }
                        if still_busy {
                            self.schedule_routine_builder_poll(chat_id, cx);
                        }
                    }
                    Err(err) => {
                        self.automations_state.builder_sending = false;
                        self.automations_state.builder_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::RoutineBuilderSendDone {
                profile_id,
                chat_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                match result {
                    Ok(_) => {
                        self.automations_state.builder_error = None;
                        self.fetch_routine_builder_messages_now(chat_id, cx);
                    }
                    Err(err) => {
                        self.automations_state.builder_sending = false;
                        self.automations_state.builder_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::RoutineBuilderStopDone {
                profile_id,
                chat_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.automations_state.builder_stopping = false;
                self.automations_state.builder_sending = false;
                if let Err(err) = result {
                    self.automations_state.builder_error = Some(err);
                } else {
                    self.fetch_routine_builder_messages_now(chat_id, cx);
                }
                cx.notify();
            }
            ShellAsyncEvent::RoutineBuilderSaveDone {
                profile_id,
                run_now,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.automations_state.builder_saving = false;
                match result {
                    Ok(resp) => {
                        self.automations_state.builder_save_error = None;
                        self.automations_state.action_notice = Some(if run_now {
                            format!("'{}' 자동화를 저장하고 바로 실행했어요.", resp.routine.name)
                        } else {
                            format!("'{}' 자동화를 저장했어요.", resp.routine.name)
                        });
                        let rt_id = resp.routine.id.clone();
                        self.fetch_routines_list(cx);
                        if let Some(run) = resp.run {
                            self.open_routine_run_detail(rt_id, run.id, cx);
                        } else {
                            self.open_routine_detail(rt_id, cx);
                        }
                    }
                    Err(err) => {
                        self.automations_state.builder_save_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::GardenerOverviewLoaded { profile_id, result } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                let was_unknown_repo = self.gardener_state.is_unknown_repo();
                self.gardener_state.overview_loading = false;
                match result {
                    Ok(ov) => {
                        self.gardener_state.overview = Some(ov);
                        self.gardener_state.overview_error = None;
                        self.gardener_state.overview_retry_after = None;
                        if !was_unknown_repo && self.gardener_state.is_unknown_repo() {
                            self.gardener_state.runs.clear();
                            self.gardener_state.runs_total = 0;
                            self.gardener_state.runs_loading_more = false;
                            self.fetch_gardener_runs_list(cx);
                            if self.gardener_state.tab == GardenerTab::Findings {
                                self.fetch_gardener_findings_list(cx);
                            }
                        }
                    }
                    Err(err) => {
                        self.gardener_state.overview_error = Some(err);
                        self.gardener_state.overview_retry_after =
                            Some(std::time::Instant::now() + std::time::Duration::from_secs(15));
                    }
                }
                self.sync_gardener_poll();
                cx.notify();
            }
            ShellAsyncEvent::GardenerRunsLoaded {
                profile_id,
                repo,
                status,
                append,
                req_seq,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !self.gardener_state.runs_request_seq.is_current(req_seq)
                    || self.gardener_state.effective_repo() != repo
                    || self.gardener_state.runs_status_filter != status
                {
                    return;
                }
                if append {
                    self.gardener_state.runs_loading_more = false;
                } else {
                    self.gardener_state.runs_loading = false;
                }
                match result {
                    Ok(resp) => {
                        if append {
                            let existing: std::collections::HashSet<i64> =
                                self.gardener_state.runs.iter().map(|r| r.id).collect();
                            for run in resp.runs {
                                if !existing.contains(&run.id) {
                                    self.gardener_state.runs.push(run);
                                }
                            }
                        } else {
                            self.gardener_state.runs = resp.runs;
                        }
                        self.gardener_state.runs_total = resp.total;
                        self.gardener_state.runs_error = None;
                    }
                    Err(err) => {
                        self.gardener_state.runs_error = Some(err);
                    }
                }
                self.sync_gardener_poll();
                cx.notify();
            }
            ShellAsyncEvent::GardenerRunLogLoaded {
                profile_id,
                run_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.gardener_state.run_log_loading = false;
                if self.gardener_state.selected_run_log_id == Some(run_id) {
                    match result {
                        Ok(log) => {
                            self.gardener_state.run_log = Some(log);
                            self.gardener_state.run_log_error = None;
                        }
                        Err(err) => {
                            self.gardener_state.run_log_error = Some(err);
                        }
                    }
                }
                self.sync_gardener_poll();
                cx.notify();
            }
            ShellAsyncEvent::GardenerPollTick { profile_id } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                if !matches!(self.route, NavRoute::Gardener) || !self.gardener_state.has_running() {
                    self.sync_gardener_poll();
                    return;
                }
                if !self.gardener_state.overview_loading {
                    self.fetch_gardener_overview_data(cx);
                }
                if !self.gardener_state.runs_loading {
                    self.fetch_gardener_runs_list(cx);
                }
                if let Some(run_id) = self.gardener_state.selected_run_log_id
                    && !self.gardener_state.run_log_loading
                {
                    self.open_gardener_run_log(run_id, cx);
                }
            }
            ShellAsyncEvent::GardenerFindingsLoaded {
                profile_id,
                repo,
                status,
                category,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.gardener_state.effective_repo() != repo
                    || self.gardener_state.finding_status_filter != status
                    || self.gardener_state.finding_category_filter != category
                {
                    return;
                }
                self.gardener_state.findings_loading = false;
                match result {
                    Ok(resp) => {
                        self.gardener_state.findings_data = Some(resp);
                        self.gardener_state.findings_error = None;
                    }
                    Err(err) => {
                        self.gardener_state.findings_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::GardenerGlobalToggleDone {
                profile_id,
                enabled,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.gardener_state.global_busy = false;
                match result {
                    Ok(()) => {
                        self.gardener_state.action_error = None;
                        self.gardener_state.notice = Some(if enabled {
                            "전역 정원사를 켰어요.".to_string()
                        } else {
                            "전역 정원사를 껐어요.".to_string()
                        });
                        self.gardener_state.notice_ticket_key = None;
                        self.gardener_state.notice_ticket_url = None;
                        self.fetch_gardener_overview_data(cx);
                    }
                    Err(err) => {
                        self.gardener_state.action_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::GardenerRepoPatchDone {
                profile_id,
                repo,
                notice,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.gardener_state.busy_repos.remove(&repo);
                match result {
                    Ok(()) => {
                        self.gardener_state.repo_errors.remove(&repo);
                        self.gardener_state.notice = Some(notice);
                        self.gardener_state.notice_ticket_key = None;
                        self.gardener_state.notice_ticket_url = None;
                        self.fetch_gardener_overview_data(cx);
                    }
                    Err(err) => {
                        self.gardener_state.repo_errors.insert(
                            repo,
                            RepoErrorState {
                                message: err,
                                can_force_run: false,
                            },
                        );
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::GardenerManualRunDone {
                profile_id,
                repo,
                force,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.gardener_state.busy_repos.remove(&repo);
                self.gardener_state.confirm_force_run_repo = None;
                match result {
                    Ok(resp) => {
                        self.gardener_state.repo_errors.remove(&repo);
                        self.gardener_state.notice = Some(format!(
                            "{repo}: 수동 정원사 분석을 시작했어요 (#{}).",
                            resp.run.id
                        ));
                        self.gardener_state.notice_ticket_key = None;
                        self.gardener_state.notice_ticket_url = None;
                        self.refresh_gardener_all(cx);
                    }
                    Err(err) => {
                        let can_force_run = !force
                            && (err.contains("승인 대기") || err.contains("열려 있는 정원사 작업"));
                        self.gardener_state.repo_errors.insert(
                            repo,
                            RepoErrorState {
                                message: err,
                                can_force_run,
                            },
                        );
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::GardenerProseAuditDone {
                profile_id,
                repo,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.gardener_state.busy_repos.remove(&repo);
                self.gardener_state.confirm_prose_audit_repo = None;
                match result {
                    Ok(resp) => {
                        self.gardener_state.repo_errors.remove(&repo);
                        self.gardener_state.notice =
                            Some(format!("{repo}: /no-prose 감사 티켓을 발행했어요."));
                        self.gardener_state.notice_ticket_key = Some(resp.ticket.key);
                        self.gardener_state.notice_ticket_url =
                            (!resp.ticket.url.is_empty()).then_some(resp.ticket.url);
                        self.refresh_gardener_all(cx);
                    }
                    Err(err) => {
                        self.gardener_state.repo_errors.insert(
                            repo,
                            RepoErrorState {
                                message: err,
                                can_force_run: false,
                            },
                        );
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::GardenerProposalApproveDone {
                profile_id,
                proposal_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.gardener_state.busy_proposal_id = None;
                self.gardener_state.confirm_approve_id = None;
                match result {
                    Ok(resp) => {
                        self.gardener_state.proposal_errors.remove(&proposal_id);
                        self.gardener_state.notice = Some(format!(
                            "제안 #{proposal_id}을 승인해 티켓을 발행했어요."
                        ));
                        self.gardener_state.notice_ticket_key = Some(resp.ticket.key);
                        self.gardener_state.notice_ticket_url =
                            (!resp.ticket.url.is_empty()).then_some(resp.ticket.url);
                        self.refresh_gardener_all(cx);
                    }
                    Err(err) => {
                        self.gardener_state
                            .proposal_errors
                            .insert(proposal_id, err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::GardenerProposalDismissDone {
                profile_id,
                proposal_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.gardener_state.busy_proposal_id = None;
                match result {
                    Ok(resp) => {
                        self.gardener_state.dismiss_open_id = None;
                        self.gardener_state.dismiss_wontfix = false;
                        self.gardener_state.dismiss_input_sync.mark_pending();
                        self.gardener_state.proposal_errors.remove(&proposal_id);
                        let wf = resp.wontfix_finding_ids.len();
                        let msg = if wf > 0 {
                            format!(
                                "제안 #{proposal_id}을 기각하고 연결된 리뷰 지적 {wf}건을 wontfix 처리했어요."
                            )
                        } else {
                            format!("제안 #{proposal_id}을 기각했어요.")
                        };
                        self.gardener_state.notice = Some(msg);
                        self.gardener_state.notice_ticket_key = None;
                        self.gardener_state.notice_ticket_url = None;
                        self.refresh_gardener_all(cx);
                    }
                    Err(err) => {
                        self.gardener_state
                            .proposal_errors
                            .insert(proposal_id, err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::GardenerFindingUpdateDone {
                profile_id,
                finding_id,
                status,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.gardener_state.busy_finding_id = None;
                match result {
                    Ok(()) => {
                        self.gardener_state.findings_error = None;
                        self.gardener_state.notice = Some(format!(
                            "리뷰 지적 #{finding_id}을 {} 상태로 바꿨어요.",
                            status.label()
                        ));
                        self.gardener_state.notice_ticket_key = None;
                        self.gardener_state.notice_ticket_url = None;
                        self.fetch_gardener_findings_list(cx);
                        self.fetch_gardener_overview_data(cx);
                    }
                    Err(err) => {
                        self.gardener_state.findings_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::MetricsLoaded { profile_id, result } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.monitoring_state.metrics_loading = false;
                match result {
                    Ok(report) => {
                        self.monitoring_state.metrics_report = Some(report);
                        self.monitoring_state.metrics_error = None;
                    }
                    Err(err) => {
                        self.monitoring_state.metrics_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::MetricsComparisonLoaded {
                profile_id,
                marker_id,
                days,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.monitoring_state.selected_marker_id != Some(marker_id)
                    || self.monitoring_state.comparison_days != days
                {
                    return;
                }
                self.monitoring_state.comparison_loading = false;
                match result {
                    Ok(report) => {
                        self.monitoring_state.comparison_report = Some(report);
                        self.monitoring_state.comparison_error = None;
                    }
                    Err(err) => {
                        self.monitoring_state.comparison_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::MetricMarkerCreated { profile_id, result } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.monitoring_state.mark_busy = false;
                match result {
                    Ok(marker) => {
                        let marker_id = marker.id;
                        if let Some(report) = self.monitoring_state.metrics_report.as_mut() {
                            report.markers.insert(0, marker);
                        }
                        self.monitoring_state.mark_modal_open = false;
                        self.monitoring_state.mark_error = None;
                        self.monitoring_state.mark_input_sync.mark_pending();
                        self.monitoring_state.metrics_tab = MetricsSubTab::Comparison;
                        self.select_comparison_marker(marker_id, cx);
                        self.fetch_metrics_data(cx);
                    }
                    Err(err) => {
                        self.monitoring_state.mark_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ChatCompactionsLoaded {
                profile_id,
                period,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.monitoring_state.compaction_period != period
                {
                    return;
                }
                self.monitoring_state.compactions_loading = false;
                match result {
                    Ok(resp) => {
                        self.monitoring_state.compactions = resp.rows;
                        self.monitoring_state.compactions_resets = resp.resets;
                        self.monitoring_state.compactions_btw = resp.btw;
                        self.monitoring_state.compactions_loaded = true;
                        self.monitoring_state.compactions_error = None;
                    }
                    Err(err) => {
                        self.monitoring_state.compactions_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::MonitoringReviewsLoaded { profile_id, result } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.monitoring_state.reviews_loading = false;
                match result {
                    Ok(reviews) => {
                        self.monitoring_state.reviews = reviews;
                        self.monitoring_state.reviews_loaded = true;
                        self.monitoring_state.reviews_error = None;
                    }
                    Err(err) => {
                        self.monitoring_state.reviews_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::MonitoringEventsLoaded { profile_id, result } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.monitoring_state.events_loading = false;
                match result {
                    Ok(events) => {
                        self.monitoring_state.events = events;
                        self.monitoring_state.events_loaded = true;
                        self.monitoring_state.events_error = None;
                    }
                    Err(err) => {
                        self.monitoring_state.events_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::TickAutomationsLoaded { profile_id, result } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.monitoring_state.tick_automations_loading = false;
                match result {
                    Ok(snap) => {
                        self.monitoring_state.tick_automations = Some(snap);
                        self.monitoring_state.tick_automations_error = None;
                    }
                    Err(err) => {
                        self.monitoring_state.tick_automations_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::SystemJobsLoaded { profile_id, result } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.monitoring_state.system_jobs_loading = false;
                match result {
                    Ok(resp) => {
                        self.monitoring_state.system_jobs = Some(resp);
                        self.monitoring_state.system_jobs_error = None;
                    }
                    Err(err) => {
                        self.monitoring_state.system_jobs_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::SystemJobLogLoaded {
                profile_id,
                job_id,
                index,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.monitoring_state.selected_job_id.as_deref() != Some(job_id.as_str())
                    || self.monitoring_state.selected_job_log_index != index
                {
                    return;
                }
                self.monitoring_state.selected_job_log_loading = false;
                match result {
                    Ok(log) => {
                        self.monitoring_state.selected_job_log = Some(log);
                        self.monitoring_state.selected_job_log_error = None;
                    }
                    Err(err) => {
                        self.monitoring_state.selected_job_log_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ConfigHistoryLoaded { profile_id, result } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.monitoring_state.history_loading = false;
                match result {
                    Ok(rows) => {
                        self.monitoring_state.history_rows = rows;
                        self.monitoring_state.history_loaded = true;
                        self.monitoring_state.history_error = None;
                        self.monitoring_state.history_page = 0;
                    }
                    Err(err) => {
                        self.monitoring_state.history_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ModelEvalLiveLoaded {
                profile_id,
                token,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.model_eval_state.live_req.finish(token).is_none()
                {
                    return;
                }
                self.model_eval_state.live_loading = false;
                match result {
                    Ok(resp) => {
                        self.model_eval_state.live_response = Some(resp);
                        self.model_eval_state.live_error = None;
                    }
                    Err(err) => {
                        self.model_eval_state.live_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ModelEvalSuitesLoaded {
                profile_id,
                token,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.model_eval_state.suites_req.finish(token).is_none()
                {
                    return;
                }
                self.model_eval_state.suites_loading = false;
                match result {
                    Ok(resp) => {
                        self.model_eval_state.suites_response = Some(resp);
                        self.model_eval_state.suites_error = None;
                        self.model_eval_state.initialize_suites_if_needed();
                        self.model_eval_state.initialize_candidates_if_needed();
                    }
                    Err(err) => {
                        self.model_eval_state.suites_error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ModelEvalRunsLoaded {
                profile_id,
                token,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.model_eval_state.runs_req.finish(token).is_none()
                {
                    return;
                }
                self.model_eval_state.runs_loading = false;
                match result {
                    Ok(resp) => {
                        self.model_eval_state.runs = resp.runs;
                        self.model_eval_state.runs_loaded = true;
                        self.model_eval_state.runs_error = None;
                        let active_id = self.model_eval_state.active_run_id();
                        self.model_eval_state.initialize_candidates_if_needed();
                        if let Some(id) = active_id {
                            let need_detail =
                                self.model_eval_state.needs_active_run_detail_refresh(id);
                            let loading_this_run =
                                self.model_eval_state.run_detail_req.in_flight() == Some(&id);
                            if need_detail && !loading_this_run {
                                self.fetch_model_eval_run_detail(id, cx);
                            }
                        } else {
                            self.model_eval_state.active_run_detail = None;
                        }
                    }
                    Err(err) => {
                        self.model_eval_state.runs_error = Some(err);
                    }
                }
                self.sync_model_eval_poll();
                cx.notify();
            }
            ShellAsyncEvent::ModelEvalRunDetailLoaded {
                profile_id,
                token,
                run_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.model_eval_state.run_detail_req.finish(token).is_none()
                {
                    return;
                }
                self.model_eval_state.run_detail_loading = false;
                if self.model_eval_state.active_run_id() != Some(run_id) {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(detail) => {
                        self.model_eval_state.active_run_detail = Some(detail);
                        self.model_eval_state.run_detail_error = None;
                    }
                    Err(err) => {
                        self.model_eval_state.run_detail_error = Some(err);
                    }
                }
                self.sync_model_eval_poll();
                cx.notify();
            }
            ShellAsyncEvent::ModelEvalStarted {
                profile_id,
                token,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.model_eval_state.start_req.finish(token).is_none()
                {
                    return;
                }
                self.model_eval_state.starting = false;
                match result {
                    Ok(resp) => {
                        let new_id = resp.run.id;
                        self.model_eval_state.runs.retain(|r| r.id != new_id);
                        self.model_eval_state.runs.insert(0, resp.run);
                        self.model_eval_state.selected_run_id = Some(new_id);
                        self.model_eval_state.active_run_detail = None;
                        self.model_eval_state.expanded_case_id = None;
                        self.model_eval_state.action_error = None;
                        self.fetch_model_eval_runs(cx);
                        self.fetch_model_eval_run_detail(new_id, cx);
                    }
                    Err(err) => {
                        self.model_eval_state.action_error = Some(err);
                    }
                }
                self.sync_model_eval_poll();
                cx.notify();
            }
            ShellAsyncEvent::ModelEvalStopped {
                profile_id,
                token,
                run_id,
                result,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || self.model_eval_state.stop_req.finish(token).is_none()
                {
                    return;
                }
                self.model_eval_state.stopping = false;
                match result {
                    Ok(resp) => {
                        if let Some(existing) =
                            self.model_eval_state.runs.iter_mut().find(|r| r.id == run_id)
                        {
                            *existing = resp.run.clone();
                        }
                        if let Some(detail) = self.model_eval_state.active_run_detail.as_mut()
                            && detail.run.id == run_id
                        {
                            detail.run = resp.run;
                        }
                        self.model_eval_state.action_error = None;
                        self.fetch_model_eval_runs(cx);
                        self.fetch_model_eval_run_detail(run_id, cx);
                    }
                    Err(err) => {
                        self.model_eval_state.action_error = Some(err);
                    }
                }
                self.sync_model_eval_poll();
                cx.notify();
            }
            ShellAsyncEvent::ModelEvalPolled {
                profile_id,
                token,
                target_run_id,
                runs_result,
                detail_result,
                finished,
            } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !self.model_eval_state.poll_slot.is_current(token)
                {
                    return;
                }
                if let Ok(resp) = runs_result {
                    self.model_eval_state.runs = resp.runs;
                    self.model_eval_state.runs_loaded = true;
                    self.model_eval_state.runs_error = None;
                }
                if let (Some(target_id), Some(Ok(detail))) = (target_run_id, detail_result)
                    && self.model_eval_state.active_run_id() == Some(target_id)
                {
                    self.model_eval_state.active_run_detail = Some(detail);
                    self.model_eval_state.run_detail_error = None;
                }
                if finished {
                    self.model_eval_state.abort_poll();
                }
                self.sync_model_eval_poll();
                cx.notify();
            }
            ShellAsyncEvent::HelpGuideLoaded { profile_id, result } => {
                if self.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                self.help_state.loading = false;
                match result {
                    Ok(text) => {
                        self.help_state.set_markdown(text);
                    }
                    Err(err) => {
                        self.help_state.error = Some(err);
                    }
                }
                cx.notify();
            }
            ShellAsyncEvent::ProfileMetaRefreshed {
                profile_id,
                url,
                probe,
            } => {
                if apply_active_profile_meta_probe(
                    &self.store,
                    self.active_profile_id.as_deref(),
                    &profile_id,
                    Some(&url),
                    probe,
                ) {
                    self.refresh_cached_profile_inputs();
                    self.sync_hub_profiles();
                    self.sync_app_menus(cx);
                    cx.notify();
                }
            }
            ShellAsyncEvent::SettingsCallback(cb) => {
                (cb.0)(self, cx);
            }
        }
    }

    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        let sec = self.global_settings_state.section;
        self.open_global_settings_section(sec, cx);
    }

    pub(crate) fn open_global_settings_section(
        &mut self,
        sec: GlobalSettingsSection,
        cx: &mut Context<Self>,
    ) {
        if self.guard_unsaved_image_viewer_navigation_without_window(cx) {
            return;
        }
        self.global_settings_state.section = sec;
        self.apply_route(NavRoute::Settings, true, cx);
    }

    pub(crate) fn open_start(&mut self, cx: &mut Context<Self>) {
        self.apply_route(NavRoute::Start, true, cx);
    }

    pub(crate) fn open_server_update(&mut self, cx: &mut Context<Self>) {
        self.apply_route(NavRoute::Update, true, cx);
    }

    pub(crate) fn dismiss_update_banner(&mut self, cx: &mut Context<Self>) {
        if let Some(rel) = &self.update_state.latest {
            self.dismissed_update_tag = Some(rel.tag_name.clone());
            cx.notify();
        }
    }

    pub(crate) fn check_for_app_update(&mut self, cx: &mut Context<Self>) {
        if self.update_state.phase.is_busy() {
            return;
        }
        self.update_state.phase = AppUpdatePhase::Checking;
        self.update_state.error = None;
        let http = self.http.clone();
        let tx = self.event_tx.clone();
        let platform = self.update_state.platform;
        let current_ver = update_check_current_version().to_string();
        self.runtime.spawn(async move {
            let updater = AppUpdater::new(http);
            let result = updater
                .check_for_update(&current_ver, platform)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::AppUpdateCheckDone { result });
        });
        cx.notify();
    }

    pub(crate) fn start_app_update_download(&mut self, cx: &mut Context<Self>) {
        if self.update_state.phase.is_busy() {
            return;
        }
        let Some(release) = self.update_state.latest.clone() else {
            return;
        };
        if let Err(err) = preflight_update_install(self.update_state.platform) {
            self.update_state.error = Some(err.to_string());
            cx.notify();
            return;
        }
        self.update_state.phase = AppUpdatePhase::Downloading;
        self.update_state.progress = Some(DownloadProgress {
            downloaded_bytes: 0,
            total_bytes: (release.asset.size > 0).then_some(release.asset.size),
        });
        self.update_state.error = None;
        let http = self.http.clone();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let updater = AppUpdater::new(http);
            let progress_tx = tx.clone();
            let mut last_percent: Option<u8> = None;
            let result = updater
                .download_and_verify(&release, |progress| {
                    let pct = progress.percent();
                    if pct != last_percent || pct.is_none() {
                        last_percent = pct;
                        let _ = progress_tx
                            .send(ShellAsyncEvent::AppUpdateDownloadProgress(progress));
                    }
                })
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::AppUpdateReadyToInstall { result });
        });
        cx.notify();
    }

    fn sync_hub_profiles(&self) {
        let _ = self.sync_tx.send(self.cached_profile_inputs.clone());
    }

    fn switch_active_session_to(
        &mut self,
        profile_id: Option<&str>,
        deleted_profile_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dashboard_state = None;
        self.active_stream_connected = false;
        self.active_status_error = None;
        self.board_state.reset_for_profile_switch();
        self.tickets_state.reset_for_profile_switch();
        self.blocked_state.reset_for_profile_switch();
        self.palette_state.reset();
        self.context_menu.close();
        if let Some(deleted_id) = deleted_profile_id {
            self.usage_state.remove_profile(deleted_id);
        }
        self.cleanup_btw_thread_on_server();
        self.webview_preview.close(cx);
        let composer_text = self.chat_composer_input.read(cx).value().to_string();
        finalize_chat_drafts_for_session_switch(
            &mut self.chat_state,
            &composer_text,
            deleted_profile_id,
        );
        self.sync_pending_chat_composer(window, cx);
        self.chat_memory_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.global_chat_state.reset_for_profile_switch();
        self.global_chat_composer_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.global_chat_rename_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.global_chat_archive_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.chat_fts_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.chat_btw_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.image_viewer_text_input_sync.reset();
        self.image_viewer_text_input_sync.begin_sync();
        self.image_viewer_text_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.image_viewer_text_input_sync.end_sync();
        self.milestones_state.reset_for_profile_switch();
        self.release_state.reset_for_profile_switch();
        self.automations_state.reset_for_profile_switch();
        self.gardener_state.reset_for_profile_switch();
        self.monitoring_state.reset_for_profile_switch();
        self.model_eval_state.reset_for_profile_switch();
        self.office_state.reset_for_profile_switch(cx);
        self.help_state.reset_for_profile_switch();
        self.copied_code_block.reset();
        self.global_settings_state.reset_for_profile_switch();
        self.project_settings_state.reset_for_profile_switch();
        self.monitoring_log_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.monitoring_mark_label_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.monitoring_history_scope_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.monitoring_history_date_from_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.monitoring_history_date_to_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.routine_inputs
            .reset_empty(&mut self.automations_state.form, window, cx);
        self.gardener_dismiss_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.tickets_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.dev_port_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.blocked_reply_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.blocked_steer_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.blocked_switch_note_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.board_reply_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.board_override_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.palette_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.chat_rename_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.chat_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        if let Some(handle) = self.dev_poll_abort.take() {
            handle.abort();
        }
        if let Some(handle) = self.run_stream_abort.take() {
            handle.abort();
        }
        if let Some(handle) = self.run_activity_poll_abort.take() {
            handle.abort();
        }
        if let Some(handle) = self.gardener_poll_abort.take() {
            handle.abort();
        }
        self.active_session.invalidate();
        let input = profile_id.and_then(|id| {
            self.cached_profile_inputs
                .iter()
                .find(|i| i.profile.id == id)
                .cloned()
        });
        let needs_direct_meta = input
            .as_ref()
            .is_some_and(|i| !tp_core::is_profile_subscribable(&i.profile, i.has_token()));
        let _ = self.switch_tx.send(input);
        if needs_direct_meta {
            self.refresh_active_profile_meta();
        }
    }

    pub(crate) fn refresh_active_profile_meta(&self) {
        let Some(profile) = self.active_profile() else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let url = profile.url;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            if let Ok(probe) = client.fetch_meta().await {
                let _ = tx.send(ShellAsyncEvent::ProfileMetaRefreshed {
                    profile_id,
                    url,
                    probe,
                });
            }
        });
    }

    pub(crate) fn active_client(&self) -> Result<(String, TpClient), String> {
        let profile = self
            .active_profile()
            .ok_or_else(|| "활성 서버 프로필이 없어요.".to_string())?;
        let token = self
            .cached_profile_inputs
            .iter()
            .find(|i| i.profile.id == profile.id)
            .and_then(|i| i.token.clone());
        let client = TpClient::with_http_client(
            ApiClientConfig::new(profile.url.clone(), token),
            self.http.clone(),
        )
        .map_err(|e| e.to_string())?;
        Ok((profile.id, client))
    }

    // ------------------------------------------------------------ Switcher & Navigation

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        if self.sidebar_collapsed {
            self.switcher_open = false;
            self.more_menu_open = false;
        }
        cx.notify();
    }

    pub(crate) fn toggle_switcher(&mut self, cx: &mut Context<Self>) {
        self.switcher_open = !self.switcher_open;
        if self.switcher_open {
            self.more_menu_open = false;
        }
        cx.notify();
    }

    pub(crate) fn close_switcher(&mut self, cx: &mut Context<Self>) {
        if self.switcher_open {
            self.switcher_open = false;
            cx.notify();
        }
    }

    pub(crate) fn toggle_more_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.more_menu_open = !self.more_menu_open;
        if self.more_menu_open {
            self.switcher_open = false;
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    pub(crate) fn close_more_menu(&mut self, cx: &mut Context<Self>) {
        if self.more_menu_open {
            self.more_menu_open = false;
            cx.notify();
        }
    }

    pub(crate) fn switch_profile_by_shortcut(
        &mut self,
        one_based_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target_id) = resolve_profile_id_by_shortcut(
            self.profile_inputs(),
            self.active_profile_id.as_deref(),
            one_based_index,
        )
        .map(str::to_string) else {
            return;
        };
        if self.active_profile_id.as_deref() == Some(target_id.as_str()) {
            return;
        }
        if self.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        if self.palette_state.open {
            self.close_command_palette(window, cx);
        }
        self.select_profile(&target_id, window, cx);
    }

    fn on_switch_profile_1(&mut self, _: &SwitchProfile1, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_profile_by_shortcut(1, window, cx);
    }

    fn on_switch_profile_2(&mut self, _: &SwitchProfile2, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_profile_by_shortcut(2, window, cx);
    }

    fn on_switch_profile_3(&mut self, _: &SwitchProfile3, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_profile_by_shortcut(3, window, cx);
    }

    fn on_switch_profile_4(&mut self, _: &SwitchProfile4, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_profile_by_shortcut(4, window, cx);
    }

    fn on_switch_profile_5(&mut self, _: &SwitchProfile5, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_profile_by_shortcut(5, window, cx);
    }

    fn on_switch_profile_6(&mut self, _: &SwitchProfile6, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_profile_by_shortcut(6, window, cx);
    }

    fn on_switch_profile_7(&mut self, _: &SwitchProfile7, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_profile_by_shortcut(7, window, cx);
    }

    fn on_switch_profile_8(&mut self, _: &SwitchProfile8, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_profile_by_shortcut(8, window, cx);
    }

    fn on_switch_profile_9(&mut self, _: &SwitchProfile9, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_profile_by_shortcut(9, window, cx);
    }

    pub(crate) fn refresh_active_view(&mut self, cx: &mut Context<Self>) {
        self.refresh_scoped_inbox(cx);
        match &self.route {
            NavRoute::Inbox => {}
            NavRoute::Blocked { .. } => {
                self.refresh_board_state(cx);
                self.reload_selected_blocked_history(cx);
            }
            NavRoute::Project {
                tab: ProjectTab::Blocked,
                ..
            } => {
                self.refresh_sidebar_projects(cx);
                self.refresh_board_state(cx);
                self.reload_selected_blocked_history(cx);
            }
            NavRoute::Project {
                tab:
                    ProjectTab::Board
                    | ProjectTab::Tickets
                    | ProjectTab::Milestones,
                ..
            } => {
                self.refresh_sidebar_projects(cx);
                self.refresh_board_state(cx);
            }
            NavRoute::Board { .. }
            | NavRoute::Tickets
            | NavRoute::Milestones { .. }
            | NavRoute::Release
            | NavRoute::WebRoute { .. } => {
                self.refresh_board_state(cx);
            }
            NavRoute::Project {
                tab: ProjectTab::Chat,
                ..
            } => {
                self.refresh_chat_view(cx);
            }
            NavRoute::Project {
                tab: ProjectTab::Settings,
                ..
            } => {
                self.load_global_config(cx);
                self.refresh_sidebar_projects(cx);
            }
            NavRoute::Settings => {
                self.load_global_config(cx);
                self.reload_active_route_data(cx);
            }
            _ => {
                self.reload_active_route_data(cx);
            }
        }
    }

    fn reload_active_route_data(&mut self, cx: &mut Context<Self>) {
        match active_route_reload_plan(&self.route) {
            ActiveRouteReload::None => {}
            ActiveRouteReload::GlobalChat => {
                let cid = self.global_chat_state.selected_id.clone();
                self.ensure_global_chat_loaded(cid, cx);
            }
            ActiveRouteReload::Automations => self.load_automations_entry_data(cx),
            ActiveRouteReload::Gardener => self.refresh_gardener_all(cx),
            ActiveRouteReload::Monitoring(sec) => self.load_monitoring_section(sec, cx),
            ActiveRouteReload::Office => self.fetch_office_automations(cx),
            ActiveRouteReload::Help => self.fetch_help_guide_data(cx),
            ActiveRouteReload::Settings => {
                let sec = self.global_settings_state.section;
                self.select_global_settings_section(sec, cx);
            }
            ActiveRouteReload::Start => self.load_start_data(cx),
            ActiveRouteReload::Update => self.load_server_update(cx),
        }
    }

    fn activate_profile_session(
        &mut self,
        profile_id: Option<&str>,
        reset_scoped_route_params: bool,
        deleted_profile_id: Option<&str>,
        reload_active_route: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.compat_modal_open = false;
        self.onboard_modal = None;
        if reset_scoped_route_params {
            self.route_history.clear();
        }
        self.switch_active_session_to(profile_id, deleted_profile_id, window, cx);
        self.reapply_active_theme(Some(window), cx);
        self.route = sanitize_route_for_profile_switch(&self.route, reset_scoped_route_params);
        self.sync_dev_server_poll();
        self.sync_office_animation();
        self.sync_tray_menu();
        if profile_id.is_some() {
            self.load_projects(None, None, false, cx);
            self.load_server_themes(cx);
            if self.usage_state.should_refresh(profile_id) {
                self.load_agent_usage(cx);
            }
            if reload_active_route {
                self.reload_active_route_data(cx);
            }
        }
        self.sync_app_menus(cx);
    }

    pub(crate) fn select_profile(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_profile_with_reload(id, true, window, cx);
    }

    fn select_profile_with_reload(
        &mut self,
        id: &str,
        reload_active_route: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.switcher_open = false;
        self.more_menu_open = false;
        if self.active_profile_id.as_deref() == Some(id) {
            cx.notify();
            return;
        }
        if self.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        if let Ok(profile) = self.store.set_active(id) {
            self.active_profile_id = Some(profile.id.clone());
            self.activate_profile_session(
                Some(&profile.id),
                true,
                None,
                reload_active_route,
                window,
                cx,
            );
            cx.notify();
        }
    }

    pub(crate) fn toggle_project_star(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let Some(profile_id) = self.active_profile_id.clone() else {
            return;
        };
        if self.store.toggle_starred_project(&profile_id, project_id).is_ok() {
            self.sync_tray_menu();
            cx.notify();
        }
    }

    pub(crate) fn open_project(
        &mut self,
        project_id: String,
        tab: ProjectTab,
        conversation_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.apply_route(
            NavRoute::Project {
                project_id,
                tab,
                conversation_id,
            },
            true,
            cx,
        );
    }

    pub(crate) fn can_navigate_back(&self) -> bool {
        self.route_history.can_go_back()
    }

    pub(crate) fn can_navigate_forward(&self) -> bool {
        self.route_history.can_go_forward()
    }

    pub(crate) fn milestone_detail_back_label(&self) -> &'static str {
        self.route_history.milestone_detail_back_label()
    }

    pub(crate) fn navigate_back(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.route_history.can_go_back() {
            return false;
        }
        if self.guard_unsaved_image_viewer_navigation_without_window(cx) {
            return false;
        }
        let Some(prev) = self.route_history.go_back(&self.route) else {
            return false;
        };
        self.apply_route(prev, false, cx);
        true
    }

    pub(crate) fn navigate_forward(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.route_history.can_go_forward() {
            return false;
        }
        if self.guard_unsaved_image_viewer_navigation_without_window(cx) {
            return false;
        }
        let Some(next) = self.route_history.go_forward(&self.route) else {
            return false;
        };
        self.apply_route(next, false, cx);
        true
    }

    pub(crate) fn navigate_back_from_milestone_detail(&mut self, cx: &mut Context<Self>) {
        if self.guard_unsaved_image_viewer_navigation_without_window(cx) {
            return;
        }
        let (target, _) = self
            .route_history
            .navigate_back_from_milestone_detail(&self.route);
        self.apply_route(target, false, cx);
    }

    pub(crate) fn navigate_back_from_global_action(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_navigate_back() {
            return false;
        }
        if self.guard_unsaved_image_viewer_navigation_without_window(cx) {
            return false;
        }
        if self.palette_state.open {
            self.palette_state.open = false;
            self.needs_root_focus = true;
        }
        self.navigate_back(cx)
    }

    pub(crate) fn navigate_forward_from_global_action(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_navigate_forward() {
            return false;
        }
        if self.guard_unsaved_image_viewer_navigation_without_window(cx) {
            return false;
        }
        if self.palette_state.open {
            self.palette_state.open = false;
            self.needs_root_focus = true;
        }
        self.navigate_forward(cx)
    }

    fn on_navigate_back(&mut self, _: &NavigateBack, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_navigate_back() && self.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        if self.palette_state.open {
            self.close_command_palette(window, cx);
        }
        self.navigate_back(cx);
    }

    fn on_navigate_forward(
        &mut self,
        _: &NavigateForward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_navigate_forward() && self.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        if self.palette_state.open {
            self.close_command_palette(window, cx);
        }
        self.navigate_forward(cx);
    }

    pub(crate) fn set_route(&mut self, route: DirectNavRoute, cx: &mut Context<Self>) {
        self.apply_route(route.into(), true, cx);
    }

    fn apply_route(&mut self, route: NavRoute, record_history: bool, cx: &mut Context<Self>) {
        if self.guard_unsaved_image_viewer_navigation_without_window(cx) {
            return;
        }
        self.switcher_open = false;
        self.more_menu_open = false;
        self.context_menu.close();
        if self.route != route {
            self.needs_root_focus = true;
        }
        if record_history {
            self.route_history.push(&self.route, &route);
        }
        if blocked_scope_of_route(&self.route) != blocked_scope_of_route(&route) {
            self.abort_blocked_run_stream();
            self.blocked_state.clear_selection();
        }
        let was_on_global_chat = matches!(self.route, NavRoute::GlobalChat { .. });
        let was_on_chat = matches!(
            self.route,
            NavRoute::Project {
                tab: ProjectTab::Chat,
                ..
            }
        );
        let was_on_model_eval = matches!(
            self.route,
            NavRoute::Monitoring(MonitoringSection::ModelEval)
        );
        let was_on_office = matches!(self.route, NavRoute::Office);
        let entry_load = plan_route_entry(&route);
        match &entry_load {
            RouteEntryLoad::GlobalChat { conversation_id } => {
                self.cleanup_btw_thread_on_server();
                self.chat_state.btw.reset();
                self.chat_state.abort_stream();
                self.chat_state.live_turn = None;
                self.chat_state.clear_pending_navigation();
                self.chat_state.clear_transient_ui();
                self.webview_preview.cancel_pending_open();
                self.route = route;
                if !was_on_global_chat {
                    let has_loaded_thread = self.global_chat_state.thread.is_some()
                        && (conversation_id.is_none()
                            || self.global_chat_state.selected_id.as_deref()
                                == conversation_id.as_deref());
                    let scroll_action = self
                        .global_chat_state
                        .scroll_tracker
                        .on_chat_entered(has_loaded_thread);
                    self.global_chat_state
                        .apply_timeline_scroll_action(scroll_action);
                }
            }
            RouteEntryLoad::ProjectChat {
                project_id,
                conversation_id,
            } => {
                self.global_chat_state.leave_view();
                self.route = route;
                if !was_on_chat {
                    let has_loaded_thread = self.chat_state.thread.is_some()
                        && self.chat_state.selected_project_id.as_deref()
                            == Some(project_id.as_str())
                        && (conversation_id.is_none()
                            || self.chat_state.selected_conversation_id.as_deref()
                                == conversation_id.as_deref());
                    let scroll_action = self
                        .chat_state
                        .scroll_tracker
                        .on_chat_entered(has_loaded_thread);
                    self.chat_state.apply_timeline_scroll_action(scroll_action);
                }
            }
            _ => {
                self.global_chat_state.leave_view();
                self.cleanup_btw_thread_on_server();
                self.chat_state.btw.reset();
                self.chat_state.abort_stream();
                self.chat_state.live_turn = None;
                self.chat_state.clear_pending_navigation();
                self.chat_state.clear_transient_ui();
                self.webview_preview.cancel_pending_open();
                self.route = route;
            }
        }
        if was_on_model_eval
            && !matches!(self.route, NavRoute::Monitoring(MonitoringSection::ModelEval))
        {
            self.model_eval_state.leave_view();
        }
        if was_on_office && !matches!(self.route, NavRoute::Office) {
            self.office_state.leave_view();
        }
        self.sync_dev_server_poll();
        self.sync_office_animation();
        self.sync_run_activity_poll();
        self.sync_gardener_poll();
        self.sync_blocked_run_stream(cx);
        self.run_route_entry_load(entry_load, cx);
        self.sync_app_menus(cx);
        cx.notify();
    }

    fn run_route_entry_load(&mut self, entry_load: RouteEntryLoad, cx: &mut Context<Self>) {
        match entry_load {
            RouteEntryLoad::None => {}
            RouteEntryLoad::GlobalChat { conversation_id } => {
                self.ensure_global_chat_loaded(conversation_id, cx);
            }
            RouteEntryLoad::ProjectChat {
                project_id,
                conversation_id,
            } => {
                self.ensure_chat_loaded(Some(project_id), conversation_id, cx);
            }
            RouteEntryLoad::ProjectSettings { project_id } => {
                self.prepare_project_settings(&project_id, cx);
            }
            RouteEntryLoad::BlockedTicket {
                project_id,
                ticket_gid,
            } => {
                self.select_blocked_ticket(project_id, ticket_gid, cx);
            }
            RouteEntryLoad::Automations => {
                self.load_automations_entry_data(cx);
            }
            RouteEntryLoad::Gardener => {
                self.refresh_gardener_all(cx);
            }
            RouteEntryLoad::Monitoring(section) => {
                self.load_monitoring_section(section, cx);
            }
            RouteEntryLoad::Office => {
                self.fetch_office_automations(cx);
            }
            RouteEntryLoad::Help => {
                if self.help_state.markdown.is_none() && !self.help_state.loading {
                    self.fetch_help_guide_data(cx);
                }
            }
            RouteEntryLoad::Settings => {
                let sec = self.global_settings_state.section;
                self.select_global_settings_section(sec, cx);
            }
            RouteEntryLoad::Start => {
                self.load_start_data(cx);
            }
            RouteEntryLoad::Update => {
                self.load_server_update(cx);
            }
        }
    }

    fn sync_dev_server_poll(&mut self) {
        let needs_poll = matches!(
            self.route,
            NavRoute::Milestones {
                milestone_gid: Some(_)
            }
        ) && self.dashboard_state.as_ref().is_some_and(|d| {
            d.dev_servers.iter().any(|s| s.alive && !s.listening)
        });
        if !needs_poll {
            if let Some(handle) = self.dev_poll_abort.take() {
                handle.abort();
            }
            return;
        }
        if self.dev_poll_abort.is_some() {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        let handle = self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                let Ok(state) = client.fetch_state().await else {
                    continue;
                };
                let still_starting = state.dev_servers.iter().any(|s| s.alive && !s.listening);
                if tx
                    .send(ShellAsyncEvent::DevPollState {
                        profile_id: profile_id.clone(),
                        state: Box::new(state),
                    })
                    .is_err()
                    || !still_starting
                {
                    break;
                }
            }
        });
        self.dev_poll_abort = Some(handle.abort_handle());
    }

    fn sync_office_animation(&mut self) {
        let needs_anim = matches!(self.route, NavRoute::Office);
        if !needs_anim {
            self.office_state.abort_anim();
            return;
        }
        if self.office_state.anim_abort.is_some() {
            return;
        }
        let tx = self.event_tx.clone();
        let handle = self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(180)).await;
                if tx.send(ShellAsyncEvent::OfficeAnimTick).is_err() {
                    break;
                }
            }
        });
        self.office_state.anim_abort = Some(handle.abort_handle());
    }

    fn sync_run_activity_poll(&mut self) {
        let on_activity_route = route_polls_run_activity(&self.route);
        let has_active_run = self.dashboard_state.as_ref().is_some_and(|d| {
            d.tickets
                .iter()
                .any(|t| tp_core::ACTIVE_RUN_STAGES.contains(&t.stage.as_str()))
        });
        if !on_activity_route || !has_active_run {
            if let Some(handle) = self.run_activity_poll_abort.take() {
                handle.abort();
            }
            if !has_active_run && !self.board_state.run_activities.is_empty() {
                self.board_state.run_activities.clear();
            }
            return;
        }
        if self.run_activity_poll_abort.is_some() {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        let handle = self.runtime.spawn(async move {
            loop {
                if let Ok(activities) = client.fetch_runs_activity(None).await
                    && tx
                        .send(ShellAsyncEvent::RunsActivityLoaded {
                            profile_id: profile_id.clone(),
                            activities,
                        })
                        .is_err()
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            }
        });
        self.run_activity_poll_abort = Some(handle.abort_handle());
    }

    fn sync_gardener_poll(&mut self) {
        let needs_poll =
            matches!(self.route, NavRoute::Gardener) && self.gardener_state.has_running();
        if !needs_poll {
            if let Some(handle) = self.gardener_poll_abort.take() {
                handle.abort();
            }
            return;
        }
        if self.gardener_poll_abort.is_some() {
            return;
        }
        let Some(profile_id) = self.active_profile_id.clone() else {
            return;
        };
        let tx = self.event_tx.clone();
        let handle = self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                if tx
                    .send(ShellAsyncEvent::GardenerPollTick {
                        profile_id: profile_id.clone(),
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        self.gardener_poll_abort = Some(handle.abort_handle());
    }

    pub(crate) fn abort_blocked_run_stream(&mut self) {
        if let Some(handle) = self.run_stream_abort.take() {
            handle.abort();
        }
        self.blocked_state.live_run_req.invalidate();
    }

    fn selected_blocked_latest_run_id(&self) -> Option<i64> {
        let gid = self.blocked_state.selected_gid.as_deref()?;
        let dashboard = self.dashboard_state.as_ref()?;
        dashboard
            .runs
            .iter()
            .filter(|r| r.ticket_gid == gid)
            .max_by_key(|r| r.id)
            .map(|r| r.id)
    }

    fn desired_live_run_target(&self) -> Option<(i64, String)> {
        blocked_scope_of_route(&self.route)?;
        let gid = self.blocked_state.selected_gid.as_deref()?;
        let dashboard = self.dashboard_state.as_ref()?;
        let ticket = dashboard.tickets.iter().find(|t| t.gid == gid);
        let run = dashboard
            .runs
            .iter()
            .filter(|r| r.ticket_gid == gid)
            .max_by_key(|r| r.id)?;
        let is_active_stage = ticket
            .is_some_and(|t| tp_core::ACTIVE_RUN_STAGES.contains(&t.stage.as_str()));
        let is_active_run = run.state.as_deref() == Some("active");
        if !is_active_stage && !is_active_run {
            return None;
        }
        let terminal = run.terminal.as_deref().unwrap_or("");
        let paused = if run.block_reason.as_deref() == Some("paused") {
            "paused"
        } else {
            "live"
        };
        let key = format!("{}:{terminal}:{paused}", run.id);
        Some((run.id, key))
    }

    pub(crate) fn sync_blocked_run_stream(&mut self, cx: &mut Context<Self>) {
        let Some((run_id, key)) = self.desired_live_run_target() else {
            let action = plan_live_run_missing_target(
                blocked_scope_of_route(&self.route).is_some(),
                self.run_stream_abort.is_some(),
                self.blocked_state.live_run.as_ref(),
                self.selected_blocked_latest_run_id(),
            );
            match action {
                LiveRunMissingTargetAction::Clear => {
                    self.abort_blocked_run_stream();
                    self.blocked_state.live_run_key = None;
                    self.blocked_state.live_run = None;
                }
                LiveRunMissingTargetAction::WaitForStreamFinish => {}
                LiveRunMissingTargetAction::FinalizeAndAbort => {
                    let was_running = self
                        .blocked_state
                        .live_run
                        .as_ref()
                        .is_some_and(|s| s.running);
                    self.abort_blocked_run_stream();
                    if let Some(live) = self.blocked_state.live_run.as_mut()
                        && live.running
                    {
                        live.running = false;
                        live.connection = tp_core::RunStreamConnection::Closed;
                    }
                    if was_running {
                        self.reload_selected_blocked_history(cx);
                    }
                }
            }
            return;
        };
        if self.blocked_state.live_run_key.as_deref() == Some(key.as_str())
            && (self.run_stream_abort.is_some()
                || self
                    .blocked_state
                    .live_run
                    .as_ref()
                    .is_some_and(|s| !s.running))
        {
            return;
        }
        self.spawn_blocked_run_stream(run_id, key, cx);
    }

    pub(crate) fn reconnect_blocked_run_stream(&mut self, cx: &mut Context<Self>) {
        let Some((run_id, key)) = self.desired_live_run_target() else {
            return;
        };
        self.spawn_blocked_run_stream(run_id, key, cx);
    }

    fn spawn_blocked_run_stream(
        &mut self,
        run_id: i64,
        key: String,
        cx: &mut Context<Self>,
    ) {
        self.abort_blocked_run_stream();
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.blocked_state.live_run_req.begin();
        self.blocked_state.live_run_key = Some(key);
        self.blocked_state.live_run = Some(tp_core::RunStreamState::new(run_id));
        let tx = self.event_tx.clone();
        let handle = self.runtime.spawn(async move {
            let mut attempt: u32 = 0;
            let mut last_running = true;
            loop {
                match client.connect_run_stream(run_id).await {
                    Ok(mut stream) => {
                        let mut finished = false;
                        while let Some(item) = stream.next_event().await {
                            match item {
                                Ok(event) => {
                                    if let tp_core::RunStreamEvent::Snapshot(ref snap) = event {
                                        attempt = 0;
                                        if let Some(running) = snap.running {
                                            last_running = running;
                                        }
                                    }
                                    let is_done =
                                        matches!(event, tp_core::RunStreamEvent::Done(_));
                                    if tx
                                        .send(ShellAsyncEvent::RunStreamEventReceived {
                                            profile_id: profile_id.clone(),
                                            req_seq,
                                            event,
                                        })
                                        .is_err()
                                    {
                                        return;
                                    }
                                    if is_done {
                                        finished = true;
                                        last_running = false;
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        if finished || !last_running {
                            let _ = tx.send(ShellAsyncEvent::RunStreamConnectionChanged {
                                profile_id: profile_id.clone(),
                                req_seq,
                                connection: tp_core::RunStreamConnection::Closed,
                            });
                            break;
                        }
                    }
                    Err(_) => {
                        if !last_running {
                            let _ = tx.send(ShellAsyncEvent::RunStreamConnectionChanged {
                                profile_id: profile_id.clone(),
                                req_seq,
                                connection: tp_core::RunStreamConnection::Closed,
                            });
                            break;
                        }
                    }
                }
                if tx
                    .send(ShellAsyncEvent::RunStreamConnectionChanged {
                        profile_id: profile_id.clone(),
                        req_seq,
                        connection: tp_core::RunStreamConnection::Reconnecting,
                    })
                    .is_err()
                {
                    return;
                }
                let backoff_ms = (1_000u64.saturating_mul(1u64 << attempt.min(4))).min(15_000);
                attempt = attempt.saturating_add(1);
                tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
            }
        });
        self.run_stream_abort = Some(handle.abort_handle());
        cx.notify();
    }

    pub(crate) fn set_ui_scale(
        &mut self,
        percent: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = normalize_ui_scale_percent(percent);
        if self.ui_scale_percent == next {
            return;
        }
        self.ui_scale_percent = next;
        let _ = self.store.set_ui_scale_percent(next);
        self.reapply_active_theme(Some(window), cx);
        cx.notify();
    }

    pub(crate) fn zoom_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = step_ui_scale_up(self.ui_scale_percent);
        self.set_ui_scale(next, window, cx);
    }

    pub(crate) fn zoom_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = step_ui_scale_down(self.ui_scale_percent);
        self.set_ui_scale(next, window, cx);
    }

    pub(crate) fn zoom_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_ui_scale(DEFAULT_UI_SCALE_PERCENT, window, cx);
    }

    fn sync_tray_visibility(&mut self) {
        let visible = effective_tray_visible(
            self.always_show_tray_icon,
            self.minimize_to_tray,
            self.window_hidden_to_tray,
        );
        self.tray_controller.set_visible(visible);
    }

    fn sync_tray_menu(&mut self) -> bool {
        let badge = summarize_tray_badge(&self.inbox_snapshot);
        let starred_ids = self
            .active_profile_id
            .as_deref()
            .map(|id| self.store.starred_projects(id))
            .unwrap_or_default();
        let profiles = self.store.profiles();
        let model = build_tray_menu_model(
            self.dashboard_state.as_ref(),
            &badge,
            &self.chat_state.projects,
            &starred_ids,
            &profiles,
            self.active_profile_id.as_deref(),
        );
        self.tray_controller.update_menu(&model)
    }

    fn activate_main_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_hidden_to_tray = false;
        self.sync_tray_visibility();
        cx.activate(true);
        window.activate_window();
    }

    fn hide_main_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_hidden_to_tray = true;
        self.sync_tray_visibility();
        #[cfg(target_os = "macos")]
        {
            let _ = window;
            cx.hide();
        }
        #[cfg(target_os = "windows")]
        window.minimize_window();
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let _ = (window, cx);
    }

    pub(crate) fn set_minimize_to_tray(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let saved = self.store.set_minimize_to_tray(enabled).unwrap_or(enabled);
        self.minimize_to_tray = saved;
        self.sync_tray_visibility();
        cx.notify();
    }

    pub(crate) fn set_always_show_tray_icon(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let saved = self
            .store
            .set_always_show_tray_icon(enabled)
            .unwrap_or(enabled);
        self.always_show_tray_icon = saved;
        self.sync_tray_visibility();
        cx.notify();
    }

    pub(crate) fn set_native_notifications_enabled(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let saved = self
            .store
            .set_native_notifications_enabled(enabled)
            .unwrap_or(enabled);
        self.native_notifications_enabled = saved;
        cx.notify();
    }

    fn on_zoom_in(&mut self, _: &ZoomIn, window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_in(window, cx);
    }

    fn on_zoom_out(&mut self, _: &ZoomOut, window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_out(window, cx);
    }

    fn on_zoom_reset(&mut self, _: &ZoomReset, window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_reset(window, cx);
    }

    // ------------------------------------------------------------ Compatibility Banner & Modal

    pub(crate) fn open_compat_modal(&mut self, cx: &mut Context<Self>) {
        self.compat_modal_open = true;
        cx.notify();
    }

    pub(crate) fn close_compat_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.compat_modal_open = false;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn dismiss_active_compat_banner(&mut self, cx: &mut Context<Self>) {
        if let Some(profile) = self.active_profile() {
            let report = evaluate_server_capabilities(
                profile.meta.as_ref(),
                &EvaluateCapabilitiesOptions {
                    is_remote: !profile.is_loopback(),
                    meta_legacy: profile.meta_legacy,
                    app_version: TP_APP_VERSION.to_string(),
                    ..EvaluateCapabilitiesOptions::default()
                },
            );
            if let Some(key) = build_compatibility_dismiss_key(&profile.id, &report) {
                self.dismissed_compat_keys.insert(key);
                cx.notify();
            }
        }
    }

    // ------------------------------------------------------------ Profile Modal

    pub(crate) fn open_add_profile_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.switcher_open = false;
        self.more_menu_open = false;
        self.next_modal_id = self.next_modal_id.wrapping_add(1);
        let state = ProfileModalState::new_add(self.next_modal_id);
        self.url_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.name_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.modal = Some(state);
        cx.notify();
    }

    pub(crate) fn open_edit_profile_modal(
        &mut self,
        profile: ServerProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.switcher_open = false;
        self.more_menu_open = false;
        self.next_modal_id = self.next_modal_id.wrapping_add(1);
        let token_res = self.store.token(&profile.id).map_err(|e| e.to_string());
        let state = ProfileModalState::new_edit(self.next_modal_id, profile.clone(), token_res);
        self.url_input.update(cx, |input, cx| {
            input.set_value(profile.url.clone(), window, cx)
        });
        self.name_input.update(cx, |input, cx| {
            input.set_value(profile.name.clone(), window, cx)
        });
        self.modal = Some(state);
        cx.notify();
    }

    pub(crate) fn close_profile_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut modal) = self.modal.take() {
            modal.abort_polling();
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn set_modal_color(&mut self, color: tp_core::ProfileColor, cx: &mut Context<Self>) {
        if let Some(modal) = self.modal.as_mut() {
            modal.color = color;
            cx.notify();
        }
    }

    pub(crate) fn clear_modal_token(&mut self, cx: &mut Context<Self>) {
        if let Some(modal) = self.modal.as_mut() {
            modal.clear_token();
            cx.notify();
        }
    }

    pub(crate) fn mark_device_code_copied(&mut self, cx: &mut Context<Self>) {
        if let Some(modal) = self.modal.as_mut()
            && let DeviceFlowState::Waiting { copied, .. } = &mut modal.device
        {
            *copied = true;
            cx.notify();
        }
    }

    pub(crate) fn probe_modal_server(
        &mut self,
        save_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        let modal_id = modal.instance_id;
        let Ok(probe_start) = modal.begin_probe(save_after) else {
            cx.notify();
            return;
        };
        let normalized = probe_start.normalized_url;
        let probe_token = probe_start.token;
        let existing_token = probe_start.existing_token;
        self.url_input.update(cx, |input, cx| {
            input.set_value(normalized.clone(), window, cx)
        });
        cx.notify();

        let http = self.http.clone();
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<ProbeOutcome, String>>();
        self.runtime.spawn(async move {
            let res = probe_server_async(http, normalized, existing_token).await;
            let _ = tx.send(res);
        });

        cx.spawn_in(window, async move |this, cx| {
            let result = match rx.await {
                Ok(res) => res,
                Err(_) => Err("서버 확인 작업이 중단됐어요.".to_string()),
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                let Some(modal) = shell.modal.as_mut() else {
                    return;
                };
                if modal.instance_id != modal_id {
                    return;
                }
                let Some(meta) = modal.probe_slot.finish(probe_token) else {
                    return;
                };
                match result {
                    Ok(outcome) => {
                        if outcome.token_cleared {
                            modal.clear_token();
                            modal.device = DeviceFlowState::Error(
                                "저장된 토큰이 만료됐어요. 다시 로그인해 주세요.".to_string(),
                            );
                        } else if let Some(login) = outcome.probed_login.clone() {
                            modal.login = Some(login);
                        }
                        if let Some(meta) = outcome.meta {
                            if modal.name.trim().is_empty() && !meta.name.trim().is_empty() {
                                let auto_name = meta.name.trim().to_string();
                                modal.name = auto_name.clone();
                                shell
                                    .name_input
                                    .update(cx, |input, cx| input.set_value(auto_name, window, cx));
                            }
                            modal.probe = ProbeState::Ok {
                                url: outcome.url.clone(),
                                meta,
                                local_no_auth: outcome.local_no_auth,
                            };
                        } else {
                            let _ = outcome.meta_legacy;
                            modal.probe = ProbeState::Legacy {
                                url: outcome.url.clone(),
                                local_no_auth: outcome.local_no_auth,
                            };
                        }
                        if meta.save_after && !outcome.token_cleared {
                            shell.finish_save_modal_profile(&outcome.url, window, cx);
                        }
                    }
                    Err(msg) => {
                        modal.probe = ProbeState::Error(msg.clone());
                        if meta.save_after {
                            modal.save_error = Some(msg);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn start_modal_device_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        modal.save_error = None;
        let normalized = match normalize_profile_url(&modal.url) {
            Ok(u) => u,
            Err(err) => {
                modal.device = DeviceFlowState::Error(err.to_string());
                cx.notify();
                return;
            }
        };
        modal.url = normalized.clone();
        modal.abort_polling();
        let modal_id = modal.instance_id;
        let device_token = modal.device_req.begin();
        modal.device = DeviceFlowState::Starting;
        self.url_input.update(cx, |input, cx| {
            input.set_value(normalized.clone(), window, cx)
        });
        cx.notify();

        let http = self.http.clone();
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<tp_core::DeviceLoginStart, String>>();
        self.runtime.spawn(async move {
            let res = async {
                let client =
                    TpClient::with_http_client(ApiClientConfig::new(normalized, None), http)
                        .map_err(|e| e.to_string())?;
                client.login_start().await.map_err(|e| e.to_string())
            }
            .await;
            let _ = tx.send(res);
        });

        let base_url_for_poll = self
            .modal
            .as_ref()
            .map(|m| m.url.clone())
            .unwrap_or_default();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |shell, _, cx| {
                let Some(modal) = shell.modal.as_mut() else {
                    return;
                };
                if modal.instance_id != modal_id
                    || !modal.device_req.is_current(device_token)
                    || modal.url != base_url_for_poll
                {
                    return;
                }
                match res {
                    Ok(device) => {
                        let pending_id = device.id.clone();
                        let mut interval_sec = device.interval.max(1);
                        let poll_base = base_url_for_poll.clone();
                        let http = shell.http.clone();
                        let event_tx = shell.event_tx.clone();
                        let handle = shell.runtime.spawn(async move {
                            let Ok(client) = TpClient::with_http_client(
                                ApiClientConfig::new(poll_base.clone(), None),
                                http,
                            ) else {
                                return;
                            };
                            loop {
                                tokio::time::sleep(std::time::Duration::from_secs(interval_sec))
                                    .await;
                                match client.login_poll(&pending_id).await {
                                    Ok(DeviceLoginPollResult::Pending { interval }) => {
                                        interval_sec = interval.max(1);
                                    }
                                    Ok(DeviceLoginPollResult::Authenticated { login, token }) => {
                                        let _ = event_tx.send(ShellAsyncEvent::DevicePollDone {
                                            base_url: poll_base,
                                            pending_id,
                                            result: Ok((login, token)),
                                        });
                                        break;
                                    }
                                    Err(err) => {
                                        let _ = event_tx.send(ShellAsyncEvent::DevicePollDone {
                                            base_url: poll_base,
                                            pending_id,
                                            result: Err(err.to_string()),
                                        });
                                        break;
                                    }
                                }
                            }
                        });
                        modal.poll_abort = Some(handle.abort_handle());
                        modal.device = DeviceFlowState::Waiting {
                            device,
                            base_url: base_url_for_poll,
                            copied: false,
                        };
                    }
                    Err(msg) => {
                        modal.device = DeviceFlowState::Error(msg);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn save_modal_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        modal.save_error = None;
        let normalized = match normalize_profile_url(&modal.url) {
            Ok(u) => u,
            Err(err) => {
                modal.save_error = Some(err.to_string());
                cx.notify();
                return;
            }
        };
        if !modal.has_checked_url(&normalized) {
            self.probe_modal_server(true, window, cx);
            return;
        }
        self.finish_save_modal_profile(&normalized, window, cx);
    }

    fn finish_save_modal_profile(
        &mut self,
        normalized_url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut modal) = self.modal.take() else {
            return;
        };
        modal.abort_polling();
        let (meta, meta_legacy) = match &modal.probe {
            ProbeState::Ok { url, meta, .. } if url == normalized_url => {
                (Some(meta.clone()), false)
            }
            ProbeState::Legacy { url, .. } if url == normalized_url => (None, true),
            _ => match modal.editing_profile() {
                Some(p) if p.url == normalized_url => (p.meta.clone(), p.meta_legacy),
                _ => (None, false),
            },
        };
        let (effective_token, effective_login) = modal.effective_auth_for_save(normalized_url);
        let token_for_upsert = if modal.token_modified {
            Some(effective_token.unwrap_or_default())
        } else {
            effective_token
        };
        let url_changed = modal
            .editing_profile()
            .is_some_and(|p| p.url != normalized_url);
        let input = UpsertProfileInput {
            id: modal.editing_profile().map(|p| p.id.clone()),
            name: modal.name.trim().to_string(),
            url: normalized_url.to_string(),
            color: modal.color,
            token: token_for_upsert,
            login: effective_login,
            meta,
            meta_legacy: Some(meta_legacy),
        };

        match self.store.upsert(input) {
            Ok(saved) => {
                let _ = self.store.set_active(&saved.id);
                let changed_profile = self.active_profile_id.as_deref() != Some(saved.id.as_str());
                self.active_profile_id = Some(saved.id.clone());
                self.refresh_cached_profile_inputs();
                self.sync_hub_profiles();
                if url_changed || modal.token_modified {
                    self.usage_state.remove_profile(&saved.id);
                }
                self.activate_profile_session(
                    Some(&saved.id),
                    changed_profile || url_changed,
                    None,
                    true,
                    window,
                    cx,
                );
                window.focus(&self.focus_handle, cx);
            }
            Err(err) => {
                modal.save_error = Some(err.to_string());
                self.modal = Some(modal);
            }
        }
        cx.notify();
    }

    pub(crate) fn delete_modal_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        let Some(editing_id) = modal.editing_profile().map(|p| p.id.clone()) else {
            return;
        };
        if !modal.confirm_delete {
            modal.confirm_delete = true;
            cx.notify();
            return;
        }
        if let Some(mut taken) = self.modal.take() {
            taken.abort_polling();
        }
        window.focus(&self.focus_handle, cx);
        let prev_active = self.active_profile_id.clone();
        let _ = self.store.delete(&editing_id);
        let next_active = self.store.active_profile().map(|p| p.id);
        self.active_profile_id = next_active.clone();
        self.refresh_cached_profile_inputs();
        self.sync_hub_profiles();
        if prev_active != next_active {
            self.activate_profile_session(
                next_active.as_deref(),
                true,
                Some(&editing_id),
                true,
                window,
                cx,
            );
        } else {
            self.chat_state.drafts.remove_profile(&editing_id);
            self.usage_state.remove_profile(&editing_id);
            self.sync_app_menus(cx);
        }
        cx.notify();
    }

    // ------------------------------------------------------------ Unified Inbox Actions

    pub(crate) fn set_inbox_scope(&mut self, scope: InboxScope, cx: &mut Context<Self>) {
        if self.inbox_state.scope == scope {
            return;
        }
        self.inbox_state.scope = scope;
        self.inbox_state.filter.priority = InboxPriorityFilter::All;
        self.inbox_state.filter.kind = "all".to_string();
        self.inbox_state.info_expanded = None;
        self.inbox_state.confirm_read_all = false;
        self.inbox_state.action_error = None;
        if scope == InboxScope::All {
            self.refresh_scoped_inbox(cx);
        }
        cx.notify();
    }

    pub(crate) fn set_inbox_priority_filter(
        &mut self,
        priority: InboxPriorityFilter,
        cx: &mut Context<Self>,
    ) {
        self.inbox_state.filter.priority = priority;
        self.inbox_state.filter.kind = "all".to_string();
        self.inbox_state.info_expanded = None;
        cx.notify();
    }

    pub(crate) fn set_inbox_kind_filter(&mut self, kind: String, cx: &mut Context<Self>) {
        self.inbox_state.filter.kind = kind;
        self.inbox_state.info_expanded = None;
        cx.notify();
    }

    pub(crate) fn reset_inbox_filters(&mut self, cx: &mut Context<Self>) {
        self.inbox_state.filter.priority = InboxPriorityFilter::All;
        self.inbox_state.filter.kind = "all".to_string();
        self.inbox_state.info_expanded = None;
        cx.notify();
    }

    pub(crate) fn toggle_inbox_info_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        self.inbox_state.info_expanded = Some(expanded);
        cx.notify();
    }

    pub(crate) fn refresh_scoped_inbox(&self, cx: &mut Context<Self>) {
        self.refresh_active_profile_meta();
        let hub = self.inbox_hub.clone();
        let scope = self.inbox_state.scope;
        let active_id = self.active_profile_id.clone();
        self.runtime.spawn(async move {
            match scope {
                InboxScope::All => hub.refresh_all().await,
                InboxScope::Current => {
                    if let Some(id) = active_id {
                        hub.refresh_profile(&id).await;
                    } else {
                        hub.refresh_all().await;
                    }
                }
            }
        });
        cx.notify();
    }

    pub(crate) fn refresh_single_profile(&self, profile_id: &str, cx: &mut Context<Self>) {
        if self.active_profile_id.as_deref() == Some(profile_id) {
            self.refresh_active_profile_meta();
        }
        let hub = self.inbox_hub.clone();
        let id = profile_id.to_string();
        self.runtime.spawn(async move {
            hub.refresh_profile(&id).await;
        });
        cx.notify();
    }

    pub(crate) fn mark_inbox_info_read(&mut self, cx: &mut Context<Self>) {
        let profiles = self.cached_profile_inputs.clone();
        let merged = merge_scoped_inbox(
            self.inbox_state.scope,
            self.active_profile_id.as_deref(),
            &profiles,
            &self.inbox_snapshot.states,
            &self.inbox_state.filter,
        );
        if merged.info_alerts_all.is_empty() {
            return;
        }
        self.inbox_state.busy = true;
        self.inbox_state.action_error = None;
        let alerts = merged.info_alerts_all;
        let http = self.http.clone();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = mark_multi_profile_info_read(&http, &alerts, &profiles).await;
            let error = if res.errors.is_empty() {
                None
            } else {
                Some(
                    res.errors
                        .into_iter()
                        .map(|e| format!("{}: {}", e.profile_name, e.message))
                        .collect::<Vec<_>>()
                        .join(" · "),
                )
            };
            let _ = tx.send(ShellAsyncEvent::InboxBatchReadDone { error });
        });
        cx.notify();
    }

    pub(crate) fn trigger_inbox_read_all(&mut self, cx: &mut Context<Self>) {
        let merged = merge_scoped_inbox(
            self.inbox_state.scope,
            self.active_profile_id.as_deref(),
            self.profile_inputs(),
            &self.inbox_snapshot.states,
            &self.inbox_state.filter,
        );
        if merged.total_all == 0 {
            return;
        }
        if !merged.urgent_alerts.is_empty() {
            self.inbox_state.confirm_read_all = true;
            cx.notify();
            return;
        }
        self.confirm_inbox_read_all(false, cx);
    }

    pub(crate) fn cancel_inbox_read_all(&mut self, cx: &mut Context<Self>) {
        self.inbox_state.confirm_read_all = false;
        cx.notify();
    }

    pub(crate) fn confirm_inbox_read_all(&mut self, include_urgent: bool, cx: &mut Context<Self>) {
        let profiles = self.cached_profile_inputs.clone();
        let merged = merge_scoped_inbox(
            self.inbox_state.scope,
            self.active_profile_id.as_deref(),
            &profiles,
            &self.inbox_snapshot.states,
            &self.inbox_state.filter,
        );
        let mut target_alerts = merged.non_urgent_alerts;
        if include_urgent {
            target_alerts.extend(merged.urgent_alerts);
        }
        if merged.all_chat_items.is_empty() && target_alerts.is_empty() {
            self.inbox_state.confirm_read_all = false;
            cx.notify();
            return;
        }
        self.inbox_state.busy = true;
        self.inbox_state.action_error = None;
        let chats = merged.all_chat_items;
        let http = self.http.clone();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = mark_multi_profile_all_read(
                &http,
                &chats,
                &target_alerts,
                include_urgent,
                &profiles,
            )
            .await;
            let error = if res.errors.is_empty() {
                None
            } else {
                Some(
                    res.errors
                        .into_iter()
                        .map(|e| format!("{}: {}", e.profile_name, e.message))
                        .collect::<Vec<_>>()
                        .join(" · "),
                )
            };
            let _ = tx.send(ShellAsyncEvent::InboxBatchReadDone { error });
        });
        cx.notify();
    }

    fn apply_inbox_navigation(
        &mut self,
        transition: InboxNavigationTransition,
        cx: &mut Context<Self>,
    ) {
        match transition {
            InboxNavigationTransition::ExternalUrl(url) => {
                cx.open_url(&url);
            }
            InboxNavigationTransition::Route(plan) => match plan.effect {
                InboxRouteEffect::None => {
                    self.apply_route(plan.route, true, cx);
                }
                InboxRouteEffect::ClearBoardProjectFilter => {
                    self.board_state.project_filter = None;
                    self.apply_route(plan.route, true, cx);
                }
                InboxRouteEffect::Settings => {
                    self.open_settings(cx);
                }
                InboxRouteEffect::Start => {
                    self.open_start(cx);
                }
                InboxRouteEffect::Update => {
                    self.open_server_update(cx);
                }
                InboxRouteEffect::Automations(target) => match target {
                    InboxAutomationsTarget::List => self.open_automations_list(cx),
                    InboxAutomationsTarget::Runs => self.open_automations_runs(cx),
                    InboxAutomationsTarget::Detail { routine_id } => {
                        self.open_routine_detail(routine_id, cx);
                    }
                    InboxAutomationsTarget::RunDetail { routine_id, run_id } => {
                        self.open_routine_run_detail(routine_id, run_id, cx);
                    }
                },
                InboxRouteEffect::Gardener { repo } => {
                    apply_gardener_repo_selection(&mut self.gardener_state, repo);
                    self.open_gardener(cx);
                }
                InboxRouteEffect::MonitoringMetrics(metrics_tab) => {
                    self.monitoring_state.metrics_tab = metrics_tab;
                    self.open_monitoring(MonitoringSection::Metrics, cx);
                }
                InboxRouteEffect::MonitoringHistory { scope } => {
                    if scope.is_empty() {
                        self.monitoring_state.history_scope.clear();
                        self.monitoring_state.history_kind = ConfigHistoryKind::All;
                    } else {
                        self.monitoring_state.history_kind = config_scope_kind(&scope);
                        self.monitoring_state.history_scope = scope;
                    }
                    self.monitoring_state.history_page = 0;
                    self.open_monitoring(MonitoringSection::SettingsHistory, cx);
                }
                InboxRouteEffect::Monitoring(section) => {
                    self.open_monitoring(section, cx);
                }
                InboxRouteEffect::Office => {
                    self.open_office(cx);
                }
                InboxRouteEffect::Help => {
                    self.open_help(cx);
                }
            },
        }
    }

    pub(crate) fn open_inbox_item(
        &mut self,
        target: InboxTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profiles = self.store.profiles();
        let plan = plan_open_inbox_item(&target, self.active_profile_id.as_deref(), &profiles);

        let transition = plan_inbox_route_transition(plan.destination);

        if plan.switched_profile {
            let reload_active_route =
                matches!(transition, InboxNavigationTransition::ExternalUrl(_));
            self.select_profile_with_reload(
                &plan.target_profile_id,
                reload_active_route,
                window,
                cx,
            );
        }

        self.apply_inbox_navigation(transition, cx);

        if plan.switched_profile {
            // Ensure routes from the previous profile never leak into the newly selected profile's history.
            self.route_history.clear();
            self.sync_app_menus(cx);
        }

        if let Ok(cfg) = self.store.client_config(target.profile_id()) {
            let http = self.http.clone();
            let tx = self.event_tx.clone();
            let profile_id = target.profile_id().to_string();
            self.runtime.spawn(async move {
                let _ = mark_inbox_target_read(&http, &target, cfg).await;
                let _ = tx.send(ShellAsyncEvent::TargetReadDone { profile_id });
            });
        }
        cx.notify();
    }

    // ------------------------------------------------------------ Board Actions

    pub(crate) fn set_board_project_filter(
        &mut self,
        project: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.board_state.project_filter = project;
        cx.notify();
    }

    pub(crate) fn refresh_board_state(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.refresh_active_profile_meta();
        self.board_state.refreshing = true;
        self.board_state.action_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let _ = client.refresh().await;
            let res = client.fetch_state().await;
            let ev = match res {
                Ok(state) => ShellAsyncEvent::BoardActionDone {
                    profile_id,
                    ticket_gid: None,
                    notice: None,
                    error: None,
                    state: Some(Box::new(state)),
                },
                Err(err) => ShellAsyncEvent::BoardActionDone {
                    profile_id,
                    ticket_gid: None,
                    notice: None,
                    error: Some(err.to_string()),
                    state: None,
                },
            };
            let _ = tx.send(ev);
        });
        cx.notify();
    }

    pub(crate) fn toggle_board_repo_picker(&mut self, ticket_gid: &str, cx: &mut Context<Self>) {
        if self.board_state.repo_picker_ticket_gid.as_deref() == Some(ticket_gid) {
            self.board_state.repo_picker_ticket_gid = None;
        } else {
            self.board_state.repo_picker_ticket_gid = Some(ticket_gid.to_string());
        }
        cx.notify();
    }

    pub(crate) fn assign_board_ticket_repo(
        &mut self,
        ticket_gid: &str,
        repo: &str,
        cx: &mut Context<Self>,
    ) {
        if self.board_state.busy_ticket_gid.as_deref() == Some(ticket_gid) {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.board_state.busy_ticket_gid = Some(ticket_gid.to_string());
        self.board_state.action_error = None;
        let gid = ticket_gid.to_string();
        let repo_owned = repo.to_string();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.assign_repo(&gid, Some(&repo_owned)).await;
            let ev = match res {
                Ok(_) => {
                    let state = client.fetch_state().await.ok().map(Box::new);
                    ShellAsyncEvent::BoardActionDone {
                        profile_id,
                        ticket_gid: Some(gid),
                        notice: Some(format!("레포를 {repo_owned}로 지정했어요.")),
                        error: None,
                        state,
                    }
                }
                Err(err) => ShellAsyncEvent::BoardActionDone {
                    profile_id,
                    ticket_gid: Some(gid),
                    notice: None,
                    error: Some(err.to_string()),
                    state: None,
                },
            };
            let _ = tx.send(ev);
        });
        cx.notify();
    }

    pub(crate) fn approve_board_ticket(
        &mut self,
        ticket_gid: &str,
        cancel: bool,
        cx: &mut Context<Self>,
    ) {
        if self.board_state.busy_ticket_gid.as_deref() == Some(ticket_gid) {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.board_state.busy_ticket_gid = Some(ticket_gid.to_string());
        self.board_state.action_error = None;
        let gid = ticket_gid.to_string();
        let req = ApproveRequest {
            ticket: gid.clone(),
            cancel,
            override_checks: None,
            override_review: None,
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.approve_ticket(&req).await;
            let ev = match res {
                Ok(_) => {
                    let state = client.fetch_state().await.ok().map(Box::new);
                    let notice = if cancel {
                        "staging 머지 승인을 취소했어요."
                    } else {
                        "staging 머지 승인을 요청했어요."
                    };
                    ShellAsyncEvent::BoardActionDone {
                        profile_id,
                        ticket_gid: Some(gid),
                        notice: Some(notice.to_string()),
                        error: None,
                        state,
                    }
                }
                Err(err) => ShellAsyncEvent::BoardActionDone {
                    profile_id,
                    ticket_gid: Some(gid),
                    notice: None,
                    error: Some(err.to_string()),
                    state: None,
                },
            };
            let _ = tx.send(ev);
        });
        cx.notify();
    }

    pub(crate) fn open_board_reply(
        &mut self,
        ticket_gid: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.board_state.replying_ticket_gid = Some(ticket_gid.to_string());
        self.board_state.action_error = None;
        self.board_reply_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn submit_board_reply(
        &mut self,
        ticket_gid: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.board_state.busy_ticket_gid.as_deref() == Some(ticket_gid) {
            return;
        }
        let text = self.board_reply_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            self.board_state.action_error = Some("답장 내용을 입력하세요.".to_string());
            cx.notify();
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let gid = ticket_gid.to_string();
        self.board_state.busy_ticket_gid = Some(gid.clone());
        self.board_state.action_error = None;
        let req = ReplyRequest {
            ticket: gid.clone(),
            text,
            project: None,
            record_id: None,
        };
        let (done_tx, done_rx) =
            tokio::sync::oneshot::channel::<Result<Option<DashboardState>, String>>();
        self.runtime.spawn(async move {
            let res = match client.reply_ticket(&req).await {
                Ok(_) => Ok(client.fetch_state().await.ok()),
                Err(err) => Err(err.to_string()),
            };
            let _ = done_tx.send(res);
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(res) = done_rx.await else {
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                if shell.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                if shell.board_state.busy_ticket_gid.as_deref() == Some(gid.as_str()) {
                    shell.board_state.busy_ticket_gid = None;
                }
                match res {
                    Ok(next_state) => {
                        shell.board_state.action_error = None;
                        shell.board_state.action_notice =
                            Some("막힘 답장을 보냈어요. 에이전트가 곧 재실행돼요.".to_string());
                        if shell.board_state.replying_ticket_gid.as_deref() == Some(gid.as_str()) {
                            shell.board_state.replying_ticket_gid = None;
                            shell
                                .board_reply_input
                                .update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        if let Some(st) = next_state {
                            shell.dashboard_state = Some(st);
                        }
                    }
                    Err(err) => {
                        shell.board_state.action_error = Some(err);
                        shell.board_state.action_notice = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn cancel_board_reply(&mut self, ticket_gid: &str, cx: &mut Context<Self>) {
        if self.board_state.busy_ticket_gid.as_deref() == Some(ticket_gid) {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let gid = ticket_gid.to_string();
        self.board_state.busy_ticket_gid = Some(gid.clone());
        self.board_state.action_error = None;
        let req = ReplyRequest {
            ticket: gid.clone(),
            text: String::new(),
            project: None,
            record_id: None,
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.reply_ticket(&req).await;
            let ev = match res {
                Ok(_) => {
                    let state = client.fetch_state().await.ok().map(Box::new);
                    ShellAsyncEvent::BoardActionDone {
                        profile_id,
                        ticket_gid: Some(gid),
                        notice: Some("보낸 답장을 취소했어요.".to_string()),
                        error: None,
                        state,
                    }
                }
                Err(err) => ShellAsyncEvent::BoardActionDone {
                    profile_id,
                    ticket_gid: Some(gid),
                    notice: None,
                    error: Some(err.to_string()),
                    state: None,
                },
            };
            let _ = tx.send(ev);
        });
        cx.notify();
    }

    pub(crate) fn skip_board_ticket(
        &mut self,
        ticket_gid: &str,
        skip: bool,
        cx: &mut Context<Self>,
    ) {
        if self.board_state.busy_ticket_gid.as_deref() == Some(ticket_gid) {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.board_state.busy_ticket_gid = Some(ticket_gid.to_string());
        self.board_state.action_error = None;
        let gid = ticket_gid.to_string();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.skip_ticket(&gid, skip).await;
            let ev = match res {
                Ok(_) => {
                    let state = client.fetch_state().await.ok().map(Box::new);
                    let notice = if skip {
                        "티켓을 건너뜀으로 옮겼어요."
                    } else {
                        "티켓을 다시 대기열로 옮겼어요."
                    };
                    ShellAsyncEvent::BoardActionDone {
                        profile_id,
                        ticket_gid: Some(gid),
                        notice: Some(notice.to_string()),
                        error: None,
                        state,
                    }
                }
                Err(err) => ShellAsyncEvent::BoardActionDone {
                    profile_id,
                    ticket_gid: Some(gid),
                    notice: None,
                    error: Some(err.to_string()),
                    state: None,
                },
            };
            let _ = tx.send(ev);
        });
        cx.notify();
    }

    pub(crate) fn drop_board_ticket(&mut self, ticket_gid: &str, cx: &mut Context<Self>) {
        if self.board_state.busy_ticket_gid.as_deref() == Some(ticket_gid) {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.board_state.busy_ticket_gid = Some(ticket_gid.to_string());
        self.board_state.action_error = None;
        let gid = ticket_gid.to_string();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.drop_ticket(&gid).await;
            let ev = match res {
                Ok(_) => {
                    let state = client.fetch_state().await.ok().map(Box::new);
                    ShellAsyncEvent::BoardActionDone {
                        profile_id,
                        ticket_gid: Some(gid),
                        notice: Some("작업을 그만두고 건너뜀으로 옮겼어요.".to_string()),
                        error: None,
                        state,
                    }
                }
                Err(err) => ShellAsyncEvent::BoardActionDone {
                    profile_id,
                    ticket_gid: Some(gid),
                    notice: None,
                    error: Some(err.to_string()),
                    state: None,
                },
            };
            let _ = tx.send(ev);
        });
        cx.notify();
    }

    pub(crate) fn pause_board_ticket(&mut self, ticket_gid: &str, cx: &mut Context<Self>) {
        if self.board_state.is_ticket_busy(ticket_gid) {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.board_state
            .busy_ticket_gids
            .insert(ticket_gid.to_string());
        self.board_state.action_error = None;
        self.board_state.action_notice = None;
        self.tickets_state.action_error = None;
        self.tickets_state.action_notice = None;
        let gid = ticket_gid.to_string();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.pause_ticket(&gid).await;
            let state = client.fetch_state().await.ok().map(Box::new);
            let ev = match res {
                Ok(_) => ShellAsyncEvent::BoardActionDone {
                    profile_id,
                    ticket_gid: Some(gid),
                    notice: Some("에이전트 실행을 일시정지했어요.".to_string()),
                    error: None,
                    state,
                },
                Err(err) => ShellAsyncEvent::BoardActionDone {
                    profile_id,
                    ticket_gid: Some(gid),
                    notice: None,
                    error: Some(err.to_string()),
                    state,
                },
            };
            let _ = tx.send(ev);
        });
        cx.notify();
    }

    pub(crate) fn resume_board_ticket(&mut self, ticket_gid: &str, cx: &mut Context<Self>) {
        if self.board_state.is_ticket_busy(ticket_gid) {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.board_state
            .busy_ticket_gids
            .insert(ticket_gid.to_string());
        self.board_state.action_error = None;
        self.board_state.action_notice = None;
        self.tickets_state.action_error = None;
        self.tickets_state.action_notice = None;
        let gid = ticket_gid.to_string();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.resume_ticket(&gid, None).await;
            let state = client.fetch_state().await.ok().map(Box::new);
            let ev = match res {
                Ok(_) => ShellAsyncEvent::BoardActionDone {
                    profile_id,
                    ticket_gid: Some(gid),
                    notice: Some("일시정지된 티켓의 재실행을 요청했어요.".to_string()),
                    error: None,
                    state,
                },
                Err(err) => ShellAsyncEvent::BoardActionDone {
                    profile_id,
                    ticket_gid: Some(gid),
                    notice: None,
                    error: Some(err.to_string()),
                    state,
                },
            };
            let _ = tx.send(ev);
        });
        cx.notify();
    }

    // ------------------------------------------------------------ Project Chat Actions

    pub(crate) fn ensure_chat_loaded(
        &mut self,
        target_project_id: Option<String>,
        target_conversation_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.ensure_chat_agent_catalog_loaded(cx);
        let Some(active_id) = self.active_profile_id.clone() else {
            return;
        };
        let same_profile = self.chat_state.loaded_profile_id.as_deref() == Some(active_id.as_str());
        if same_profile && !self.chat_state.projects.is_empty() {
            if let Some(pid) = target_project_id {
                self.select_chat_project(pid, target_conversation_id, cx);
            } else if let Some(cid) = target_conversation_id {
                self.select_chat_conversation(cid, cx);
            } else if let Some(cid) = self.chat_state.selected_conversation_id.clone() {
                if let Some(pid) = self.chat_state.selected_project_id.clone() {
                    self.route = NavRoute::Project {
                        project_id: pid,
                        tab: ProjectTab::Chat,
                        conversation_id: Some(cid.clone()),
                    };
                }
                self.load_chat_thread(cid, cx);
            } else if let Some(pid) = self.chat_state.selected_project_id.clone() {
                self.route = NavRoute::Project {
                    project_id: pid.clone(),
                    tab: ProjectTab::Chat,
                    conversation_id: None,
                };
                self.load_chat_conversations(pid, None, cx);
            } else if let Some(first_pid) = self.chat_state.projects.first().map(|p| p.id.clone()) {
                self.select_chat_project(first_pid, None, cx);
            }
            return;
        }
        self.load_projects(target_project_id, target_conversation_id, true, cx);
    }

    pub(crate) fn refresh_chat_view(&mut self, cx: &mut Context<Self>) {
        self.refresh_active_profile_meta();
        self.ensure_chat_agent_catalog_loaded(cx);
        let (route_pid, route_cid) = match &self.route {
            NavRoute::Project {
                project_id,
                tab: ProjectTab::Chat,
                conversation_id,
            } => (Some(project_id.clone()), conversation_id.clone()),
            _ => (None, None),
        };
        let pid = self.chat_state.selected_project_id.clone().or(route_pid);
        let cid = self
            .chat_state
            .selected_conversation_id
            .clone()
            .or(route_cid);
        self.load_projects(pid, cid, true, cx);
    }

    pub(crate) fn refresh_sidebar_projects(&mut self, cx: &mut Context<Self>) {
        self.load_projects(None, None, false, cx);
    }

    fn refresh_chat_on_topic_update(&mut self, cx: &mut Context<Self>) {
        if let Some(pid) = self.chat_state.selected_project_id.clone() {
            self.load_chat_conversations(pid, None, cx);
            if self.chat_state.pending_conversation_target.is_none()
                && let Some(cid) = self.chat_state.selected_conversation_id.clone()
                && self.chat_state.stream_abort.is_none()
            {
                self.load_chat_thread(cid, cx);
            }
        }
    }

    pub(crate) fn load_projects(
        &mut self,
        target_project_id: Option<String>,
        target_conversation_id: Option<String>,
        select_for_chat: bool,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.chat_state.begin_projects_load(
            target_project_id,
            target_conversation_id,
            select_for_chat,
        );
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_projects()
                .await
                .map(|r| r.projects)
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatProjectsLoaded {
                profile_id,
                req_seq,
                result,
            });
        });
        cx.notify();
    }

    fn current_chat_draft_key(&self) -> Option<ChatDraftKey> {
        ChatDraftKey::from_selection(
            self.active_profile_id.as_deref(),
            self.chat_state.selected_project_id.as_deref(),
            self.chat_state.selected_conversation_id.as_deref(),
        )
    }

    fn save_active_chat_draft_text(&mut self, text: String) {
        let Some(key) = self
            .chat_state
            .active_draft_key
            .clone()
            .or_else(|| self.current_chat_draft_key())
        else {
            return;
        };
        self.chat_state.active_draft_key = Some(key.clone());
        self.chat_state.drafts.set_text(key, text);
    }

    fn sync_active_chat_draft_state(&mut self, cx: &mut Context<Self>) {
        let current_text = self.chat_composer_input.read(cx).value().to_string();
        let next_key = self.current_chat_draft_key();
        self.chat_state
            .switch_active_draft(next_key, &current_text);
    }

    pub(crate) fn sync_pending_chat_composer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.chat_state.composer_sync.take_pending() {
            return;
        }
        let target_text = self.chat_state.active_draft_text();
        self.chat_state.composer_sync.begin_sync();
        self.chat_composer_input
            .update(cx, |input, cx| input.set_value(target_text, window, cx));
        self.chat_state.composer_sync.end_sync();
    }

    pub(crate) fn select_chat_project(
        &mut self,
        project_id: String,
        target_conversation_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.chat_state.pending_projects_target = None;
        self.chat_state.pending_conversation_target = target_conversation_id.clone();
        self.ensure_chat_agent_catalog_loaded(cx);
        let changed = self.chat_state.selected_project_id.as_deref() != Some(project_id.as_str());
        if changed {
            self.cleanup_btw_thread_on_server();
            self.chat_state.btw.reset();
            self.chat_state.memory_modal.reset();
            self.chat_state.search_modal.reset();
            self.chat_state.archive_modal_open = false;
            self.chat_state.resetting = false;
            self.chat_state.reset_notice = None;
            self.chat_state.agent_req.invalidate();
            self.chat_state.agent_updating = false;
            self.chat_state.agent_error = None;
            self.chat_state.agent_picker_open = false;
            self.chat_state.abort_stream();
            self.chat_state.clear_transient_ui();
            self.webview_preview.cancel_pending_open();
            self.chat_state.selected_project_id = Some(project_id.clone());
            self.chat_state.conversations.clear();
            self.chat_state.selected_conversation_id = None;
            self.chat_state.main_conversation_id = None;
            if !self.chat_state.conversation_search_query.is_empty() {
                self.chat_state.conversation_search_query.clear();
                self.chat_state.search_input_sync.mark_pending();
            }
            self.chat_state.new_draft_mode = false;
            self.chat_state.thread = None;
            self.chat_state.loading_older = false;
            self.chat_state.load_older_error = None;
            self.chat_state.load_older_req.invalidate();
            self.chat_state.live_turn = None;
            self.chat_state.send_error = None;
            let scroll_action = self.chat_state.scroll_tracker.reset();
            self.chat_state.apply_timeline_scroll_action(scroll_action);
        } else if target_conversation_id.is_some() {
            self.chat_state.new_draft_mode = false;
        }
        self.sync_active_chat_draft_state(cx);
        self.route = NavRoute::Project {
            project_id: project_id.clone(),
            tab: ProjectTab::Chat,
            conversation_id: target_conversation_id
                .clone()
                .or_else(|| self.chat_state.selected_conversation_id.clone()),
        };
        let resume_cid = if !changed && target_conversation_id.is_none() {
            self.chat_state.selected_conversation_id.clone()
        } else {
            None
        };
        self.load_chat_main(project_id.clone(), target_conversation_id.clone(), cx);
        self.load_chat_conversations(project_id, target_conversation_id, cx);
        if let Some(cid) = resume_cid
            && self.chat_state.stream_abort.is_none()
        {
            self.load_chat_thread(cid, cx);
        }
    }

    fn load_chat_main(
        &mut self,
        project_id: String,
        target_conversation_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.chat_state.main_req.begin();
        let tx = self.event_tx.clone();
        let pid = project_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_main_conversation(&pid)
                .await
                .map(|r| r.conversation)
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatMainLoaded {
                profile_id,
                project_id: pid,
                req_seq,
                target_conversation_id,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn return_to_main_chat_timeline(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(main_id) = self.chat_state.main_conversation_id.clone() {
            self.select_chat_conversation(main_id, cx);
            self.sync_pending_chat_composer(window, cx);
            cx.notify();
        } else if let Some(pid) = self.chat_state.selected_project_id.clone() {
            self.chat_state.selected_conversation_id = None;
            self.chat_state.invalidate_artifact_preview_requests();
            self.webview_preview.cancel_pending_open();
            self.chat_state.pending_conversation_target = None;
            self.load_chat_main(pid, None, cx);
        }
    }

    pub(crate) fn reset_active_chat_session(&mut self, cx: &mut Context<Self>) {
        if !self.chat_state.can_reset() {
            return;
        }
        let Some(project_id) = self.chat_state.selected_project_id.clone() else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let conv_id = self
            .chat_state
            .main_conversation_id
            .clone()
            .or_else(|| self.chat_state.selected_conversation_id.clone());
        self.chat_state.resetting = true;
        self.chat_state.reset_notice = None;
        self.chat_state.send_error = None;
        let tx = self.event_tx.clone();
        let pid = project_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .reset_chat_session(Some(&pid), conv_id.as_deref())
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatResetDone {
                profile_id,
                project_id: pid,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn sync_pending_chat_memory_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.chat_state.memory_modal.input_sync.take_pending() {
            return;
        }
        let content = self.chat_state.memory_modal.content.clone();
        self.chat_state.memory_modal.input_sync.begin_sync();
        self.chat_memory_input
            .update(cx, |input, cx| input.set_value(content, window, cx));
        self.chat_state.memory_modal.input_sync.end_sync();
    }

    pub(crate) fn open_chat_memory_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project_id) = self.chat_state.selected_project_id.clone() else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.chat_state.memory_modal.open = true;
        self.chat_state.memory_modal.project_id = Some(project_id.clone());
        let req_seq = self.chat_state.memory_modal.req.begin();
        self.chat_state.memory_modal.loading = true;
        self.chat_state.memory_modal.loaded = false;
        self.chat_state.memory_modal.saving = false;
        self.chat_state.memory_modal.content.clear();
        self.chat_state.memory_modal.updated_at = None;
        self.chat_state.memory_modal.updated_by = None;
        self.chat_state.memory_modal.error = None;
        self.chat_state.memory_modal.notice = None;
        self.chat_state.memory_modal.input_sync.clear_pending();
        self.chat_state.memory_modal.input_sync.begin_sync();
        self.chat_memory_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.chat_state.memory_modal.input_sync.end_sync();
        let tx = self.event_tx.clone();
        let pid = project_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_project_memory(&pid)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatMemoryLoaded {
                profile_id,
                project_id: pid,
                req_seq,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn close_chat_memory_modal(&mut self, cx: &mut Context<Self>) {
        self.chat_state.memory_modal.open = false;
        self.chat_state.memory_modal.error = None;
        self.chat_state.memory_modal.notice = None;
        cx.notify();
    }

    pub(crate) fn save_chat_memory(&mut self, cx: &mut Context<Self>) {
        if !self.chat_state.memory_modal.can_save() {
            return;
        }
        let Some(project_id) = self.chat_state.memory_modal.project_id.clone() else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let content = self.chat_memory_input.read(cx).value().to_string();
        self.chat_state.memory_modal.content = content.clone();
        if self.chat_state.memory_modal.is_over_limit() {
            return;
        }
        self.chat_state.memory_modal.saving = true;
        self.chat_state.memory_modal.error = None;
        self.chat_state.memory_modal.notice = None;
        let tx = self.event_tx.clone();
        let pid = project_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .save_project_memory(&pid, &content)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatMemorySaved {
                profile_id,
                project_id: pid,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn open_chat_search_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project_id) = self.chat_state.selected_project_id.clone() else {
            return;
        };
        let changed = self.chat_state.search_modal.project_id.as_deref() != Some(project_id.as_str());
        if changed {
            self.chat_state.search_modal.reset();
            self.chat_fts_search_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.chat_state.search_modal.open = true;
        self.chat_state.search_modal.project_id = Some(project_id);
        self.chat_fts_search_input
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn close_chat_search_modal(&mut self, cx: &mut Context<Self>) {
        self.chat_state.search_modal.open = false;
        cx.notify();
    }

    pub(crate) fn submit_chat_fts_search(&mut self, cx: &mut Context<Self>) {
        let Some(project_id) = self
            .chat_state
            .search_modal
            .project_id
            .clone()
            .or_else(|| self.chat_state.selected_project_id.clone())
        else {
            return;
        };
        let query = self.chat_fts_search_input.read(cx).value().trim().to_string();
        self.chat_state.search_modal.query = query.clone();
        if query.is_empty() {
            self.chat_state.search_modal.results.clear();
            self.chat_state.search_modal.searched = false;
            self.chat_state.search_modal.error = None;
            cx.notify();
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.chat_state.search_modal.req.begin();
        self.chat_state.search_modal.loading = true;
        self.chat_state.search_modal.error = None;
        let tx = self.event_tx.clone();
        let pid = project_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .search_chat_messages(&pid, &query, Some(30))
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatFtsSearchLoaded {
                profile_id,
                project_id: pid,
                req_seq,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn open_chat_search_result(
        &mut self,
        conversation_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chat_state.search_modal.open = false;
        self.select_chat_conversation(conversation_id, cx);
        self.sync_pending_chat_composer(window, cx);
        cx.notify();
    }

    pub(crate) fn open_chat_archive_modal(&mut self, cx: &mut Context<Self>) {
        if self.chat_state.selected_project_id.is_none() {
            return;
        }
        self.chat_state.archive_modal_open = true;
        if let Some(pid) = self.chat_state.selected_project_id.clone() {
            self.load_chat_conversations(pid, None, cx);
        }
        cx.notify();
    }

    fn cleanup_btw_thread_on_server(&mut self) {
        let Some(thread_id) = self.chat_state.btw.thread_id.take() else {
            return;
        };
        self.chat_state.btw.abort_stream();
        if let Ok((_, client)) = self.active_client() {
            self.runtime.spawn(async move {
                let _ = client.delete_btw(&thread_id).await;
            });
        }
    }

    pub(crate) fn toggle_btw_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_state.btw.open {
            self.close_btw_panel(window, cx);
        } else {
            self.open_btw_panel(window, cx);
        }
    }

    pub(crate) fn open_btw_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project_id) = self.chat_state.selected_project_id.clone() else {
            return;
        };
        if self.chat_state.btw.project_id.as_deref() != Some(project_id.as_str()) {
            self.cleanup_btw_thread_on_server();
            self.chat_state.btw.reset();
            self.chat_btw_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.chat_state.btw.open = true;
        self.chat_state.btw.project_id = Some(project_id);
        self.chat_btw_input
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn close_btw_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cleanup_btw_thread_on_server();
        self.chat_state.btw.reset();
        self.chat_btw_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn submit_btw_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.chat_state.btw.can_send() {
            return;
        }
        let text = self.chat_btw_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        if self.active_client().is_err() {
            return;
        }
        self.chat_btw_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.send_btw_question(text, cx);
    }

    fn send_btw_question(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(project_id) = self
            .chat_state
            .btw
            .project_id
            .clone()
            .or_else(|| self.chat_state.selected_project_id.clone())
        else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let thread_id = self.chat_state.btw.thread_id.clone();
        let session_seq = self.chat_state.btw.session.current();
        self.chat_state.btw.open = true;
        self.chat_state.btw.project_id = Some(project_id.clone());
        self.chat_state.btw.sending = true;
        self.chat_state.btw.error = None;
        self.chat_state.btw.notice = None;
        let optimistic_id = -(self.chat_state.btw.messages.len() as i64 + 1);
        self.chat_state.btw.messages.push(tp_core::ChatMessage {
            id: optimistic_id,
            role: "user".to_string(),
            text: Some(text.clone()),
            ts: chrono::Utc::now().to_rfc3339(),
            ..tp_core::ChatMessage::default()
        });
        self.chat_state.btw.scroll_handle.scroll_to_bottom();

        let tx = self.event_tx.clone();
        let pid = project_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .send_btw_message(Some(&pid), thread_id.as_deref(), &text, &[])
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatBtwSendDone {
                profile_id,
                project_id: pid,
                session_seq,
                optimistic_id,
                client,
                result,
            });
        });
        cx.notify();
    }

    fn start_btw_stream(
        &mut self,
        thread_id: String,
        message_id: Option<i64>,
        initial: ChatLiveTurn,
        cx: &mut Context<Self>,
    ) {
        let Ok((_, client)) = self.active_client() else {
            return;
        };
        let seq = self.chat_state.btw.begin_stream();
        self.chat_state.btw.live_turn = Some(initial);
        let tx = self.event_tx.clone();
        let tid = thread_id.clone();
        let handle = self.runtime.spawn(async move {
            match client.connect_btw_stream(&tid, message_id).await {
                Ok(mut stream) => {
                    while let Some(item) = stream.next_event().await {
                        match item {
                            Ok(event) => {
                                let is_done = matches!(event, ChatBtwStreamEvent::Done(_));
                                if tx
                                    .send(ShellAsyncEvent::ChatBtwStreamEventReceived {
                                        seq,
                                        thread_id: tid.clone(),
                                        event,
                                    })
                                    .is_err()
                                {
                                    return;
                                }
                                if is_done {
                                    return;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let _ = tx.send(ShellAsyncEvent::ChatBtwStreamDisconnected {
                        seq,
                        thread_id: tid,
                    });
                }
                Err(_) => {
                    let _ = tx.send(ShellAsyncEvent::ChatBtwStreamDisconnected {
                        seq,
                        thread_id: tid,
                    });
                }
            }
        });
        self.chat_state.btw.stream_abort = Some(handle.abort_handle());
        cx.notify();
    }

    pub(crate) fn stop_btw_turn(&mut self, cx: &mut Context<Self>) {
        if self.chat_state.btw.stopping {
            return;
        }
        let Some(thread_id) = self.chat_state.btw.thread_id.clone() else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.chat_state.btw.stopping = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let error = client.stop_btw(&thread_id).await.err().map(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatBtwStopDone {
                profile_id,
                thread_id,
                error,
            });
        });
        cx.notify();
    }

    pub(crate) fn promote_btw_message(&mut self, message_id: i64, cx: &mut Context<Self>) {
        if self.chat_state.btw.promoting_message_id.is_some() {
            return;
        }
        let Some(project_id) = self.chat_state.btw.project_id.clone() else {
            return;
        };
        let Some(thread_id) = self.chat_state.btw.thread_id.clone() else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.chat_state.btw.promoting_message_id = Some(message_id);
        self.chat_state.btw.error = None;
        self.chat_state.btw.notice = None;
        let req = ChatBtwPromoteRequest {
            thread_id: Some(thread_id),
            message_id: Some(message_id),
            project: Some(project_id.clone()),
            text: None,
            mode: Some("append".to_string()),
        };
        let session_seq = self.chat_state.btw.session.current();
        let tx = self.event_tx.clone();
        let pid = project_id.clone();
        self.runtime.spawn(async move {
            let result = client.promote_btw(&req).await.map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatBtwPromoteDone {
                profile_id,
                project_id: pid,
                session_seq,
                message_id,
                result,
            });
        });
        cx.notify();
    }

    fn load_chat_conversations(
        &mut self,
        project_id: String,
        target_conversation_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self
            .chat_state
            .begin_conversations_load(target_conversation_id);
        let tx = self.event_tx.clone();
        let pid = project_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_conversations(&pid)
                .await
                .map(|r| r.conversations)
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatConversationsLoaded {
                profile_id,
                project_id: pid,
                req_seq,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn handle_chat_timeline_layout_metrics(
        &mut self,
        expected_conversation_id: Option<&str>,
        offset_y: f32,
        max_offset_y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(
            self.route,
            NavRoute::Project {
                tab: ProjectTab::Chat,
                ..
            }
        ) {
            return;
        }
        if self.chat_state.selected_conversation_id.as_deref() != expected_conversation_id {
            return;
        }
        let action = self
            .chat_state
            .scroll_tracker
            .on_layout_metrics(offset_y, max_offset_y);
        if matches!(
            action,
            ChatScrollAction::ScrollToBottom | ChatScrollAction::PreserveOffset { .. }
        ) {
            self.chat_state.apply_timeline_scroll_action(action);
            window.refresh();
            cx.notify();
            return;
        }
        let has_more = self
            .chat_state
            .thread
            .as_ref()
            .is_some_and(|t| t.has_more && t.next_before.is_some());
        if self.chat_state.scroll_tracker.should_load_older(
            offset_y,
            max_offset_y,
            has_more,
            self.chat_state.loading_older,
            self.chat_state.load_older_error.is_some(),
        ) {
            self.load_older_chat_messages(cx);
        }
    }

    pub(crate) fn load_older_chat_messages(&mut self, cx: &mut Context<Self>) {
        if self.chat_state.loading_older {
            return;
        }
        let Some(cid) = self.chat_state.selected_conversation_id.clone() else {
            return;
        };
        let Some(before) = self
            .chat_state
            .thread
            .as_ref()
            .filter(|t| t.conversation.id == cid && t.has_more)
            .and_then(|t| t.next_before)
        else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.chat_state.load_older_req.begin();
        self.chat_state.loading_older = true;
        self.chat_state.load_older_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_messages_page(&cid, Some(DEFAULT_CHAT_PAGE_LIMIT), Some(before))
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatOlderMessagesLoaded {
                profile_id,
                conversation_id: cid,
                req_seq,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn select_chat_conversation(
        &mut self,
        conversation_id: String,
        cx: &mut Context<Self>,
    ) {
        self.chat_state.pending_conversation_target = None;
        self.chat_state.new_draft_mode = false;
        let changed =
            self.chat_state.selected_conversation_id.as_deref() != Some(conversation_id.as_str());
        if changed {
            self.chat_state.abort_stream();
            self.chat_state.clear_transient_ui();
            self.chat_state.agent_req.invalidate();
            self.chat_state.agent_updating = false;
            self.webview_preview.cancel_pending_open();
            self.chat_state.selected_conversation_id = Some(conversation_id.clone());
            self.chat_state.thread = None;
            self.chat_state.live_turn = None;
            self.chat_state.send_error = None;
        }
        self.sync_active_chat_draft_state(cx);
        let scroll_action = self
            .chat_state
            .scroll_tracker
            .on_conversation_selected(&conversation_id);
        self.chat_state.apply_timeline_scroll_action(scroll_action);
        if let Some(pid) = self.chat_state.selected_project_id.clone() {
            self.route = NavRoute::Project {
                project_id: pid,
                tab: ProjectTab::Chat,
                conversation_id: Some(conversation_id.clone()),
            };
        }
        self.load_chat_thread(conversation_id, cx);
    }

    fn load_chat_thread(&mut self, conversation_id: String, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.chat_state.thread_loading = true;
        self.chat_state.thread_error = None;
        let tx = self.event_tx.clone();
        let cid = conversation_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_messages_page(&cid, Some(DEFAULT_CHAT_PAGE_LIMIT), None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatThreadLoaded {
                profile_id,
                conversation_id: cid,
                result,
            });
        });
        cx.notify();
    }

    fn mark_active_chat_read(&self, conversation_id: &str, upto: i64) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let cid = conversation_id.to_string();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            if client.mark_chat_read(&cid, Some(upto)).await.is_ok() {
                let _ = tx.send(ShellAsyncEvent::TargetReadDone { profile_id });
            }
        });
    }

    pub(crate) fn select_new_chat_repo(&mut self, repo: String, cx: &mut Context<Self>) {
        self.sync_active_chat_draft_state(cx);
        if let Some(key) = self.current_chat_draft_key()
            && key.target == ChatDraftTarget::NewDraft
        {
            self.chat_state.drafts.set_selected_repo(key, Some(repo));
            self.chat_state.send_error = None;
            cx.notify();
        }
    }

    fn ensure_chat_agent_catalog_loaded(&mut self, cx: &mut Context<Self>) {
        if self.global_settings_state.config.is_none() && !self.global_settings_state.loading {
            self.load_global_config(cx);
        }
        if self.global_settings_state.agent_models.is_none()
            && !self.global_settings_state.agent_models_loading
        {
            self.load_agent_models(false, cx);
        }
    }

    pub(crate) fn toggle_chat_agent_picker(&mut self, cx: &mut Context<Self>) {
        if !self.chat_state.agent_picker_open {
            if !self.chat_state.can_change_agent() {
                return;
            }
            self.ensure_chat_agent_catalog_loaded(cx);
            self.chat_state.agent_error = None;
            self.chat_state.agent_picker_open = true;
        } else {
            self.chat_state.agent_picker_open = false;
        }
        cx.notify();
    }

    pub(crate) fn select_chat_agent_tool(&mut self, tool: Option<String>, cx: &mut Context<Self>) {
        let next = chat_agent_select_tool(tool.as_deref());
        self.apply_chat_agent_selection(next, cx);
    }

    pub(crate) fn select_chat_agent_model(
        &mut self,
        model: Option<String>,
        valid_efforts: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let global_conf = self
            .global_settings_state
            .config
            .as_ref()
            .map(|c| &c.config.global);
        let current_override = self.chat_state.active_agent_override();
        let effective = self.chat_state.effective_chat_agent(global_conf);
        let next = chat_agent_select_model(
            current_override.as_ref(),
            &effective,
            model.as_deref(),
            &valid_efforts,
        );
        self.apply_chat_agent_selection(next, cx);
    }

    pub(crate) fn select_chat_agent_effort(
        &mut self,
        effort: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let global_conf = self
            .global_settings_state
            .config
            .as_ref()
            .map(|c| &c.config.global);
        let current_override = self.chat_state.active_agent_override();
        let effective = self.chat_state.effective_chat_agent(global_conf);
        let next = chat_agent_select_effort(current_override.as_ref(), &effective, effort.as_deref());
        self.apply_chat_agent_selection(next, cx);
    }

    fn apply_chat_agent_selection(&mut self, next_agent: Option<AgentConf>, cx: &mut Context<Self>) {
        if !self.chat_state.can_change_agent() {
            return;
        }
        let Some(project_id) = self.chat_state.selected_project_id.clone() else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let target_cid = self
            .chat_state
            .active_target_conversation_id()
            .map(str::to_string);

        if let Some(cid) = target_cid {
            let req_seq = self.chat_state.agent_req.begin();
            self.chat_state.agent_updating = true;
            self.chat_state.agent_error = None;
            let tx = self.event_tx.clone();
            let cid_req = cid.clone();
            let pid_req = project_id.clone();
            self.runtime.spawn(async move {
                let result = client
                    .set_chat_agent(Some(&cid_req), Some(&pid_req), next_agent.as_ref())
                    .await
                    .map(|r| r.conversation)
                    .map_err(|e| e.to_string());
                let _ = tx.send(ShellAsyncEvent::ChatAgentUpdated {
                    profile_id,
                    conversation_id: cid_req,
                    req_seq,
                    result,
                });
            });
        } else {
            self.sync_active_chat_draft_state(cx);
            let key = ChatDraftKey::new_draft(&profile_id, &project_id);
            self.chat_state.drafts.set_selected_agent(key, next_agent);
            self.chat_state.agent_error = None;
        }
        cx.notify();
    }

    pub(crate) fn send_project_chat_clarify_answer(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_active_chat_draft_state(cx);
        self.sync_pending_chat_composer(window, cx);
        let trimmed = text.trim().to_string();
        if trimmed.is_empty()
            || !self.chat_state.can_send()
            || self.chat_state.stopping
            || self
                .chat_state
                .thread
                .as_ref()
                .is_some_and(|t| t.busy.is_some())
        {
            return;
        }
        let Some(project_id) = self.chat_state.selected_project_id.clone() else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(cid) = self
            .chat_state
            .selected_conversation_id
            .clone()
            .or_else(|| self.chat_state.main_conversation_id.clone())
        else {
            return;
        };
        let send_key = ChatDraftKey::conversation(&profile_id, &project_id, &cid);
        self.chat_state.active_draft_key = Some(send_key.clone());
        self.chat_state.drafts.mark_sending(send_key.clone());
        self.chat_state.send_error = None;
        self.chat_state.agent_picker_open = false;

        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<Result<i64, String>>();
        let cid_req = cid.clone();
        self.runtime.spawn(async move {
            let res = client
                .send_chat_message(&cid_req, &trimmed, &[])
                .await
                .map(|r| r.turn)
                .map_err(|e| e.to_string());
            let _ = done_tx.send(res);
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(res) = done_rx.await else {
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.chat_state.drafts.finish_sending(&send_key);
                shell.handle_async_event(
                    ShellAsyncEvent::ChatSendDone {
                        profile_id,
                        conversation_id: cid,
                        result: res,
                    },
                    window,
                    cx,
                );
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn submit_chat_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_active_chat_draft_state(cx);
        self.sync_pending_chat_composer(window, cx);
        let raw_text = self.chat_composer_input.read(cx).value().to_string();
        let text = raw_text.trim().to_string();
        if self.chat_state.draft_attachments.is_empty()
            && let Some(btw_question) = parse_btw_command(&text).map(str::to_string)
        {
            match self.chat_state.plan_main_composer_btw(&btw_question) {
                MainComposerBtwAction::Ignore => {}
                MainComposerBtwAction::RejectBusy => {
                    self.chat_state.btw.open = true;
                    self.chat_state.send_error = Some(
                        "현재 /btw 응답이 진행 중이에요. 응답이 끝나거나 중단한 뒤 다시 전송해 주세요."
                            .to_string(),
                    );
                    cx.notify();
                }
                MainComposerBtwAction::OpenOnly => {
                    if let Some(key) = self.chat_state.active_draft_key.clone() {
                        self.chat_state.drafts.clear(&key);
                    }
                    self.chat_state.send_error = None;
                    self.chat_state.composer_sync.begin_sync();
                    self.chat_composer_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    self.chat_state.composer_sync.end_sync();
                    self.open_btw_panel(window, cx);
                }
                MainComposerBtwAction::OpenAndSend(question) => {
                    if self.active_client().is_err() {
                        return;
                    }
                    if let Some(key) = self.chat_state.active_draft_key.clone() {
                        self.chat_state.drafts.clear(&key);
                    }
                    self.chat_state.send_error = None;
                    self.chat_state.composer_sync.begin_sync();
                    self.chat_composer_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    self.chat_state.composer_sync.end_sync();
                    self.open_btw_panel(window, cx);
                    self.send_btw_question(question, cx);
                }
            }
            return;
        }
        if !self.chat_state.can_send() {
            return;
        }
        if text.is_empty() && self.chat_state.draft_attachments.is_empty() {
            return;
        }
        let send_files = match build_chat_send_files(&self.chat_state.draft_attachments) {
            Ok(files) => files,
            Err(err) => {
                self.chat_state.send_error = Some(err);
                cx.notify();
                return;
            }
        };
        let Some(project_id) = self.chat_state.selected_project_id.clone() else {
            self.chat_state.send_error = Some("먼저 프로젝트를 선택하세요.".to_string());
            cx.notify();
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let target_cid = self
            .chat_state
            .selected_conversation_id
            .clone()
            .or_else(|| self.chat_state.main_conversation_id.clone());
        if target_cid.is_none() && !self.chat_state.new_draft_mode {
            self.chat_state.send_error = Some(
                "메인 타임라인을 불러오는 중이에요. 잠시 후 다시 시도해 주세요.".to_string(),
            );
            cx.notify();
            return;
        }
        let send_key = match target_cid.as_deref() {
            Some(cid) => ChatDraftKey::conversation(&profile_id, &project_id, cid),
            None => ChatDraftKey::new_draft(&profile_id, &project_id),
        };
        self.chat_state.active_draft_key = Some(send_key.clone());
        self.chat_state.drafts.save_composer(
            send_key.clone(),
            raw_text,
            self.chat_state.draft_attachments.clone(),
        );
        self.chat_state.drafts.mark_sending(send_key.clone());
        self.chat_state.send_error = None;
        self.chat_state.agent_picker_open = false;

        if let Some(cid) = target_cid {
            let (done_tx, done_rx) = tokio::sync::oneshot::channel::<Result<i64, String>>();
            let cid_req = cid.clone();
            self.runtime.spawn(async move {
                let res = client
                    .send_chat_message(&cid_req, &text, &send_files)
                    .await
                    .map(|r| r.turn)
                    .map_err(|e| e.to_string());
                let _ = done_tx.send(res);
            });
            cx.spawn_in(window, async move |this, cx| {
                let Ok(res) = done_rx.await else {
                    return;
                };
                let _ = this.update_in(cx, |shell, window, cx| {
                    let should_clear_active = shell.chat_state.drafts.complete_send(
                        &send_key,
                        shell.chat_state.active_draft_key.as_ref(),
                        res.is_ok(),
                    );
                    if should_clear_active {
                        shell.chat_state.composer_sync.clear_pending();
                        shell.chat_state.composer_sync.begin_sync();
                        shell
                            .chat_composer_input
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        shell.chat_state.composer_sync.end_sync();
                        shell.chat_state.draft_attachments.clear();
                        shell.chat_state.draft_images.clear();
                    }
                    shell.handle_async_event(
                        ShellAsyncEvent::ChatSendDone {
                            profile_id,
                            conversation_id: cid,
                            result: res,
                        },
                        window,
                        cx,
                    );
                });
            })
            .detach();
            cx.notify();
        } else {
            let selected_repo = self.chat_state.active_new_draft_repo();
            let selected_agent = self.chat_state.active_new_draft_agent();
            let (done_tx, done_rx) =
                tokio::sync::oneshot::channel::<Result<(String, Result<i64, String>), String>>();
            let pid_req = project_id.clone();
            self.runtime.spawn(async move {
                let outcome = match client
                    .create_conversation_with_agent(
                        &pid_req,
                        selected_repo.as_deref(),
                        selected_agent.as_ref(),
                    )
                    .await
                {
                    Ok(created) => {
                        let send_res = client
                            .send_chat_message(&created.id, &text, &send_files)
                            .await
                            .map(|r| r.turn)
                            .map_err(|e| e.to_string());
                        Ok((created.id, send_res))
                    }
                    Err(err) => Err(err.to_string()),
                };
                let _ = done_tx.send(outcome);
            });
            cx.spawn_in(window, async move |this, cx| {
                let Ok(outcome) = done_rx.await else {
                    return;
                };
                let _ = this.update_in(cx, |shell, window, cx| match outcome {
                    Ok((new_id, send_res)) => {
                        let succeeded = send_res.is_ok();
                        let still_on_send_key =
                            shell.chat_state.active_draft_key.as_ref() == Some(&send_key);
                        let should_clear_active = shell.chat_state.drafts.complete_send(
                            &send_key,
                            shell.chat_state.active_draft_key.as_ref(),
                            succeeded,
                        );
                        if should_clear_active {
                            shell.chat_state.composer_sync.clear_pending();
                            shell.chat_state.composer_sync.begin_sync();
                            shell
                                .chat_composer_input
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            shell.chat_state.composer_sync.end_sync();
                            shell.chat_state.draft_attachments.clear();
                            shell.chat_state.draft_images.clear();
                        } else if !succeeded {
                            let created_key =
                                ChatDraftKey::conversation(&profile_id, &project_id, &new_id);
                            shell
                                .chat_state
                                .drafts
                                .move_composer_draft(&send_key, created_key);
                        }
                        if shell.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                            return;
                        }
                        if still_on_send_key
                            && shell.chat_state.selected_project_id.as_deref()
                                == Some(project_id.as_str())
                        {
                            shell.chat_state.new_draft_mode = false;
                            shell.chat_state.selected_conversation_id = Some(new_id.clone());
                            shell.chat_state.active_draft_key = Some(ChatDraftKey::conversation(
                                &profile_id,
                                &project_id,
                                &new_id,
                            ));
                            shell.route = NavRoute::Project {
                                project_id: project_id.clone(),
                                tab: ProjectTab::Chat,
                                conversation_id: Some(new_id.clone()),
                            };
                            shell.load_chat_conversations(
                                project_id.clone(),
                                Some(new_id.clone()),
                                cx,
                            );
                        } else if shell.chat_state.selected_project_id.as_deref()
                            == Some(project_id.as_str())
                        {
                            shell.load_chat_conversations(project_id.clone(), None, cx);
                        }
                        shell.handle_async_event(
                            ShellAsyncEvent::ChatSendDone {
                                profile_id,
                                conversation_id: new_id,
                                result: send_res,
                            },
                            window,
                            cx,
                        );
                    }
                    Err(err) => {
                        let still_on_send_key =
                            shell.chat_state.active_draft_key.as_ref() == Some(&send_key);
                        shell.chat_state.drafts.complete_send(
                            &send_key,
                            shell.chat_state.active_draft_key.as_ref(),
                            false,
                        );
                        if still_on_send_key {
                            shell.chat_state.send_error = Some(err);
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
            cx.notify();
        }
    }

    fn active_profile_supports_fetch_sse(&self) -> bool {
        let Some(profile) = self.active_profile() else {
            return true;
        };
        evaluate_server_capabilities(
            profile.meta.as_ref(),
            &EvaluateCapabilitiesOptions {
                is_remote: !profile.is_loopback(),
                meta_legacy: profile.meta_legacy,
                app_version: TP_APP_VERSION.to_string(),
                ..EvaluateCapabilitiesOptions::default()
            },
        )
        .supports_fetch_sse
    }

    fn schedule_chat_fallback_poll(&mut self, conversation_id: String, delay_ms: u64) {
        self.chat_state.abort_fallback_poll();
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        let handle = self.runtime.spawn(async move {
            if delay_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            }
            let result = client
                .fetch_messages_page(&conversation_id, Some(DEFAULT_CHAT_PAGE_LIMIT), None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatThreadLoaded {
                profile_id,
                conversation_id,
                result,
            });
        });
        self.chat_state.fallback_poll_abort = Some(handle.abort_handle());
    }

    fn start_chat_stream(
        &mut self,
        conversation_id: String,
        turn: Option<i64>,
        initial: ChatLiveTurn,
        delay_ms: u64,
        cx: &mut Context<Self>,
    ) {
        let Ok((_, client)) = self.active_client() else {
            return;
        };
        let seq = self.chat_state.begin_stream();
        self.chat_state.live_turn = Some(initial);
        let tx = self.event_tx.clone();
        let cid = conversation_id.clone();
        let handle = self.runtime.spawn(async move {
            if delay_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            }
            match client.connect_chat_stream(&cid, turn).await {
                Ok(mut stream) => {
                    while let Some(item) = stream.next_event().await {
                        match item {
                            Ok(event) => {
                                let is_done = matches!(event, ChatStreamEvent::Done(_));
                                if tx
                                    .send(ShellAsyncEvent::ChatStreamEventReceived {
                                        seq,
                                        conversation_id: cid.clone(),
                                        event,
                                    })
                                    .is_err()
                                {
                                    return;
                                }
                                if is_done {
                                    return;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let _ = tx.send(ShellAsyncEvent::ChatStreamDisconnected {
                        seq,
                        conversation_id: cid,
                    });
                }
                Err(_) => {
                    let _ = tx.send(ShellAsyncEvent::ChatStreamDisconnected {
                        seq,
                        conversation_id: cid,
                    });
                }
            }
        });
        self.chat_state.stream_abort = Some(handle.abort_handle());
        cx.notify();
    }

    pub(crate) fn stop_active_chat_turn(&mut self, cx: &mut Context<Self>) {
        if self.chat_state.stopping {
            return;
        }
        let Some(cid) = self.chat_state.selected_conversation_id.clone() else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.chat_state.stopping = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let error = client.stop_chat(&cid).await.err().map(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatStopDone {
                profile_id,
                conversation_id: cid,
                error,
            });
        });
        cx.notify();
    }

    // ------------------------------------------------------------ Milestone, Dev Server & Release Actions

    pub(crate) fn submit_milestone_done(
        &mut self,
        parent_gid: &str,
        cancel: bool,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if self.milestones_state.done_busy_gid.is_some() {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let parent = parent_gid.to_string();
        self.milestones_state.done_busy_gid = Some(parent.clone());
        self.milestones_state.action_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = match client.milestone_done(&parent, cancel, force).await {
                Ok(_) => Ok(client.fetch_state().await.ok().map(Box::new)),
                Err(err) => Err(err),
            };
            let _ = tx.send(ShellAsyncEvent::MilestoneDoneFinished {
                profile_id,
                parent_gid: parent,
                cancel,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn focus_dev_port_input(
        &mut self,
        gid: &str,
        default_port: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial = self
            .milestones_state
            .dev_panels
            .get(gid)
            .map(|p| p.alt_port_text.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| default_port.to_string());
        self.milestones_state.active_dev_port_gid = Some(gid.to_string());
        self.milestones_state
            .dev_panels
            .entry(gid.to_string())
            .or_default()
            .alt_port_text = initial.clone();
        self.dev_port_input
            .update(cx, |input, cx| input.set_value(initial, window, cx));
        cx.notify();
    }

    pub(crate) fn dev_server_check(
        &mut self,
        gid: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let gid_owned = gid.to_string();
        let panel = self
            .milestones_state
            .dev_panels
            .entry(gid_owned.clone())
            .or_default();
        if panel.busy.is_some() {
            return;
        }
        panel.busy = Some("check".to_string());
        panel.error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.dev_check(&gid_owned).await;
            let (result, state) = match res {
                Ok(check) => {
                    let st = if check.running.is_some() {
                        client.fetch_state().await.ok().map(Box::new)
                    } else {
                        None
                    };
                    (Ok(check), st)
                }
                Err(err) => (Err(err.to_string()), None),
            };
            let _ = tx.send(ShellAsyncEvent::DevCheckDone {
                profile_id,
                gid: gid_owned,
                result,
                state,
            });
        });
        cx.notify();
    }

    pub(crate) fn dev_server_start(
        &mut self,
        gid: &str,
        port: Option<u16>,
        kill: bool,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let gid_owned = gid.to_string();
        let panel = self
            .milestones_state
            .dev_panels
            .entry(gid_owned.clone())
            .or_default();
        if panel.busy.is_some() {
            return;
        }
        panel.busy = Some(if kill { "kill" } else { "start" }.to_string());
        panel.error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = match client.dev_start(&gid_owned, port, kill).await {
                Ok(_) => Ok(client.fetch_state().await.ok().map(Box::new)),
                Err(err) => Err(err),
            };
            let _ = tx.send(ShellAsyncEvent::DevStartDone {
                profile_id,
                gid: gid_owned,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn dev_server_stop(&mut self, gid: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let gid_owned = gid.to_string();
        let panel = self
            .milestones_state
            .dev_panels
            .entry(gid_owned.clone())
            .or_default();
        if panel.busy.is_some() {
            return;
        }
        panel.busy = Some("stop".to_string());
        panel.error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let (error, state) = match client.dev_stop(&gid_owned).await {
                Ok(_) => (None, client.fetch_state().await.ok().map(Box::new)),
                Err(err) => (Some(err.to_string()), None),
            };
            let _ = tx.send(ShellAsyncEvent::DevStopDone {
                profile_id,
                gid: gid_owned,
                error,
                state,
            });
        });
        cx.notify();
    }

    pub(crate) fn dev_server_restart(
        &mut self,
        gid: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let gid_owned = gid.to_string();
        let panel = self
            .milestones_state
            .dev_panels
            .entry(gid_owned.clone())
            .or_default();
        if panel.busy.is_some() {
            return;
        }
        panel.busy = Some("check".to_string());
        panel.error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let _ = client.dev_stop(&gid_owned).await;
            let state = client.fetch_state().await.ok().map(Box::new);
            let result = client.dev_check(&gid_owned).await.map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::DevCheckDone {
                profile_id,
                gid: gid_owned,
                result,
                state,
            });
        });
        cx.notify();
    }

    pub(crate) fn submit_deploy(&mut self, req: DeployRequest, cx: &mut Context<Self>) {
        if self.release_state.busy {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.release_state.busy = true;
        self.release_state.action_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let ev = match client.deploy(&req).await {
                Ok(_) => ShellAsyncEvent::ReleaseActionDone {
                    profile_id,
                    notice: Some("배포 요청을 기록했어요. 호스트가 곧 시작해요.".to_string()),
                    error: None,
                    state: client.fetch_state().await.ok().map(Box::new),
                },
                Err(err) => ShellAsyncEvent::ReleaseActionDone {
                    profile_id,
                    notice: None,
                    error: Some(err.to_string()),
                    state: None,
                },
            };
            let _ = tx.send(ev);
        });
        cx.notify();
    }

    pub(crate) fn cancel_deploy_request(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.release_state.busy {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.release_state.busy = true;
        self.release_state.action_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let ev = match client.cancel_deploy(id).await {
                Ok(_) => ShellAsyncEvent::ReleaseActionDone {
                    profile_id,
                    notice: Some(format!("배포 #{id} 요청을 취소했어요.")),
                    error: None,
                    state: client.fetch_state().await.ok().map(Box::new),
                },
                Err(err) => ShellAsyncEvent::ReleaseActionDone {
                    profile_id,
                    notice: None,
                    error: Some(err.to_string()),
                    state: None,
                },
            };
            let _ = tx.send(ev);
        });
        cx.notify();
    }

    pub(crate) fn toggle_release_hold(&mut self, hold: bool, cx: &mut Context<Self>) {
        if self.release_state.busy {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.release_state.busy = true;
        self.release_state.action_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let ev = match client.set_release_hold(hold).await {
                Ok(_) => ShellAsyncEvent::ReleaseActionDone {
                    profile_id,
                    notice: Some(if hold {
                        "평일 자동 배포를 보류했어요.".to_string()
                    } else {
                        "배포 보류를 해제했어요.".to_string()
                    }),
                    error: None,
                    state: client.fetch_state().await.ok().map(Box::new),
                },
                Err(err) => ShellAsyncEvent::ReleaseActionDone {
                    profile_id,
                    notice: None,
                    error: Some(err.to_string()),
                    state: None,
                },
            };
            let _ = tx.send(ev);
        });
        cx.notify();
    }
    // ------------------------------------------------------------ Usage, Command Palette, Tickets, Blocked, Board Advanced, Chat Attachments

    pub(crate) fn all_profiles(&self) -> Vec<ServerProfile> {
        self.store.profiles()
    }

    pub(crate) fn starred_projects_for(&self, profile_id: &str) -> Vec<String> {
        self.store.starred_projects(profile_id)
    }

    pub(crate) fn load_agent_usage(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(req_seq) = self.usage_state.begin_load(&profile_id) else {
            return;
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client.fetch_agent_usage().await.map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::UsageLoaded {
                profile_id,
                req_seq,
                result,
            });
        });
        cx.notify();
    }

    fn on_open_command_palette(
        &mut self,
        _: &OpenCommandPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        if self.palette_state.open {
            self.close_command_palette(window, cx);
        } else {
            self.open_command_palette(window, cx);
        }
    }

    pub(crate) fn open_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        self.palette_state.open = true;
        self.palette_state.query.clear();
        self.palette_state.selected_index = 0;
        self.switcher_open = false;
        self.more_menu_open = false;
        self.context_menu.close();
        self.palette_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_state.reset();
        self.context_menu.close();
        self.palette_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn move_palette_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = current_palette_results(self).len();
        if len == 0 {
            self.palette_state.selected_index = 0;
            return;
        }
        let cur = self.palette_state.selected_index.min(len - 1) as isize;
        let next = (cur + delta).rem_euclid(len as isize) as usize;
        self.palette_state.selected_index = next;
        cx.notify();
    }

    pub(crate) fn activate_selected_palette_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = current_palette_results(self);
        if items.is_empty() {
            return;
        }
        let idx = self.palette_state.selected_index.min(items.len() - 1);
        let target = items[idx].target.clone();
        self.activate_palette_target(target, window, cx);
    }

    pub(crate) fn activate_palette_target(
        &mut self,
        target: PaletteTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_command_palette(window, cx);
        match target {
            PaletteTarget::Screen(key) => match key.as_str() {
                "inbox" => self.set_route(DirectNavRoute::Inbox, cx),
                "chat" => self.set_route(
                    DirectNavRoute::GlobalChat {
                        conversation_id: None,
                    },
                    cx,
                ),
                "board" => self.set_route(
                    DirectNavRoute::Board {
                        ticket_key: None,
                        ticket_gid: None,
                        project_id: None,
                    },
                    cx,
                ),
                "tickets" => self.set_route(DirectNavRoute::Tickets, cx),
                "blocked" => self.open_blocked_ticket(None, None, cx),
                "milestones" => self.set_route(
                    DirectNavRoute::Milestones {
                        milestone_gid: None,
                    },
                    cx,
                ),
                "release" => self.set_route(DirectNavRoute::Release, cx),
                "office" => self.open_office(cx),
                "automations" => self.open_automations_list(cx),
                "gardener" => self.open_gardener(cx),
                "monitoring" => self.open_monitoring(MonitoringSection::Hub, cx),
                "metrics" => self.open_monitoring(MonitoringSection::Metrics, cx),
                "model-eval" => self.open_monitoring(MonitoringSection::ModelEval, cx),
                "dispatch" => self.open_monitoring(MonitoringSection::Dispatch, cx),
                "reviews" => self.open_monitoring(MonitoringSection::Reviews, cx),
                "deploy" => self.open_monitoring(MonitoringSection::Deploy, cx),
                "cleanup" => self.open_monitoring(MonitoringSection::Cleanup, cx),
                "log" => self.open_monitoring(MonitoringSection::Log, cx),
                "system-jobs" => self.open_monitoring(MonitoringSection::SystemJobs, cx),
                "history" => self.open_monitoring(MonitoringSection::SettingsHistory, cx),
                "help" => self.open_help(cx),
                "settings" => self.open_settings(cx),
                _ => {}
            },
            PaletteTarget::Project { project_id } => {
                self.open_project(project_id, ProjectTab::Chat, None, cx);
            }
            PaletteTarget::Ticket { key, gid } => {
                self.set_route(
                    DirectNavRoute::Board {
                        ticket_key: Some(key),
                        ticket_gid: Some(gid),
                        project_id: None,
                    },
                    cx,
                );
            }
            PaletteTarget::Milestone { gid } => {
                self.set_route(
                    DirectNavRoute::Milestones {
                        milestone_gid: Some(gid),
                    },
                    cx,
                );
            }
            PaletteTarget::Profile { profile_id } => {
                self.select_profile(&profile_id, window, cx);
            }
        }
    }

    pub(crate) fn open_blocked_ticket(
        &mut self,
        project_id: Option<String>,
        ticket_gid: impl Into<Option<String>>,
        cx: &mut Context<Self>,
    ) {
        let gid = ticket_gid.into();
        self.apply_route(
            NavRoute::Blocked {
                project_id,
                ticket_gid: gid,
            },
            true,
            cx,
        );
    }

    fn resolve_selected_blocked_project_id(&self) -> Option<String> {
        let gid = self.blocked_state.selected_gid.as_deref()?;
        self.blocked_state
            .selected_project_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .or_else(|| {
                let d = self.dashboard_state.as_ref()?;
                let t = d.tickets.iter().find(|t| t.gid == gid)?;
                tp_core::resolve_ticket_project_id(d, &self.chat_state.projects, t)
            })
    }

    pub(crate) fn select_blocked_ticket(
        &mut self,
        project_id: Option<String>,
        gid: String,
        cx: &mut Context<Self>,
    ) {
        let resolved_pid = project_id
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                let d = self.dashboard_state.as_ref()?;
                let t = d.tickets.iter().find(|t| t.gid == gid)?;
                tp_core::resolve_ticket_project_id(d, &self.chat_state.projects, t)
            });

        self.blocked_state.selected_gid = Some(gid);
        self.blocked_state.selected_project_id = resolved_pid;
        self.blocked_state.action_req.invalidate();
        self.blocked_state.action_busy = false;
        self.blocked_state.intervention_busy = None;
        self.blocked_state.history = None;
        self.blocked_state.error = None;
        self.blocked_state.action_error = None;
        self.blocked_state.action_notice = None;
        self.blocked_state.confirm_drop_gid = None;
        self.blocked_state.switch_agent_open = false;
        self.blocked_state.switch_agent_tool = "claude".to_string();
        self.blocked_state.switch_agent_model = None;
        self.blocked_state.switch_agent_effort = None;
        self.blocked_state.intervention_inputs_sync.mark_pending();
        self.blocked_state.expanded_review_entries.clear();
        self.abort_blocked_run_stream();
        self.blocked_state.live_run = None;
        self.blocked_state.live_run_key = None;
        self.sync_blocked_run_stream(cx);
        self.reload_selected_blocked_history(cx);
    }

    pub(crate) fn reload_selected_blocked_history(&mut self, cx: &mut Context<Self>) {
        let Some(gid) = self.blocked_state.selected_gid.clone() else {
            return;
        };
        let Some(project_id) = self.resolve_selected_blocked_project_id() else {
            self.blocked_state.selected_project_id = None;
            self.blocked_state.history_req.invalidate();
            self.blocked_state.loading = false;
            self.blocked_state.history = None;
            self.blocked_state.error = None;
            cx.notify();
            return;
        };
        self.blocked_state.selected_project_id = Some(project_id.clone());
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.blocked_state.history_req.begin();
        self.blocked_state.loading = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_ticket_history(&project_id, &gid)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::TicketHistoryLoaded {
                profile_id,
                req_seq,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn submit_blocked_reply(
        &mut self,
        project: String,
        gid: String,
        record_id: Option<String>,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blocked_state.is_busy() {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.blocked_state.action_req.begin();
        self.blocked_state.action_busy = true;
        self.blocked_state.action_error = None;
        self.blocked_state.action_notice = None;
        let sent_trimmed = text.trim().to_string();
        let should_clear = !sent_trimmed.is_empty();
        let notice = if should_clear {
            Some("답장을 보내고 재실행을 요청했어요.".to_string())
        } else {
            Some("보낸 답장을 취소했어요.".to_string())
        };
        let (done_tx, done_rx) =
            tokio::sync::oneshot::channel::<(Option<String>, Option<Box<DashboardState>>)>();
        self.runtime.spawn(async move {
            let req = ReplyRequest {
                ticket: gid,
                text,
                project: (!project.is_empty()).then_some(project),
                record_id,
            };
            let error = client.reply_ticket(&req).await.err().map(|e| e.to_string());
            let state = client.fetch_state().await.ok().map(Box::new);
            let _ = done_tx.send((error, state));
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok((error, state)) = done_rx.await else {
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                if error.is_none()
                    && should_clear
                    && shell.active_profile_id.as_deref() == Some(profile_id.as_str())
                    && shell.blocked_state.action_req.is_current(req_seq)
                    && shell.blocked_reply_input.read(cx).value().trim() == sent_trimmed
                {
                    shell
                        .blocked_reply_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                shell.handle_async_event(
                    ShellAsyncEvent::BlockedActionDone {
                        profile_id,
                        req_seq,
                        notice: if error.is_none() { notice } else { None },
                        error,
                        state,
                    },
                    window,
                    cx,
                );
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn submit_blocked_drop(&mut self, gid: String, cx: &mut Context<Self>) {
        if self.blocked_state.is_busy() {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.blocked_state.action_req.begin();
        self.blocked_state.action_busy = true;
        self.blocked_state.action_error = None;
        self.blocked_state.action_notice = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let error = client.drop_ticket(&gid).await.err().map(|e| e.to_string());
            let state = client.fetch_state().await.ok().map(Box::new);
            let notice = error
                .is_none()
                .then(|| "작업을 그만두고 건너뜀으로 옮겼어요.".to_string());
            let _ = tx.send(ShellAsyncEvent::BlockedActionDone {
                profile_id,
                req_seq,
                notice,
                error,
                state,
            });
        });
        cx.notify();
    }

    pub(crate) fn toggle_blocked_switch_agent(&mut self, cx: &mut Context<Self>) {
        if self.blocked_state.is_busy() {
            return;
        }
        if !self.blocked_state.switch_agent_open {
            self.ensure_chat_agent_catalog_loaded(cx);
            self.blocked_state.switch_agent_open = true;
        } else {
            self.blocked_state.switch_agent_open = false;
        }
        cx.notify();
    }

    pub(crate) fn select_blocked_switch_tool(&mut self, tool: String, cx: &mut Context<Self>) {
        if self.blocked_state.is_busy() {
            return;
        }
        self.blocked_state.apply_switch_agent_tool_change(tool);
        cx.notify();
    }

    pub(crate) fn select_blocked_switch_model(
        &mut self,
        model: Option<String>,
        valid_efforts: &[String],
        cx: &mut Context<Self>,
    ) {
        if self.blocked_state.is_busy() {
            return;
        }
        self.blocked_state
            .apply_switch_agent_model_change(model, valid_efforts);
        cx.notify();
    }

    pub(crate) fn select_blocked_switch_effort(
        &mut self,
        effort: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.blocked_state.is_busy() {
            return;
        }
        self.blocked_state.switch_agent_effort = effort;
        cx.notify();
    }

    pub(crate) fn submit_blocked_pause(&mut self, gid: String, cx: &mut Context<Self>) {
        if self.blocked_state.is_busy() {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.blocked_state.action_req.begin();
        self.blocked_state.intervention_busy =
            Some(crate::blocked_view::BlockedInterventionKind::Pause);
        self.blocked_state.action_error = None;
        self.blocked_state.action_notice = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let error = client.pause_ticket(&gid).await.err().map(|e| e.to_string());
            let state = client.fetch_state().await.ok().map(Box::new);
            let notice = error
                .is_none()
                .then(|| "에이전트 실행을 일시정지했어요.".to_string());
            let _ = tx.send(ShellAsyncEvent::BlockedActionDone {
                profile_id,
                req_seq,
                notice,
                error,
                state,
            });
        });
        cx.notify();
    }

    pub(crate) fn submit_blocked_resume(
        &mut self,
        gid: String,
        text: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blocked_state.is_busy() {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.blocked_state.action_req.begin();
        self.blocked_state.intervention_busy =
            Some(crate::blocked_view::BlockedInterventionKind::Resume);
        self.blocked_state.action_error = None;
        self.blocked_state.action_notice = None;
        let sent_trimmed = text.as_deref().map(str::trim).unwrap_or("").to_string();
        let had_text = !sent_trimmed.is_empty();
        let (done_tx, done_rx) =
            tokio::sync::oneshot::channel::<(Option<String>, Option<Box<DashboardState>>)>();
        self.runtime.spawn(async move {
            let error = client
                .resume_ticket(&gid, text.as_deref())
                .await
                .err()
                .map(|e| e.to_string());
            let state = client.fetch_state().await.ok().map(Box::new);
            let _ = done_tx.send((error, state));
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok((error, state)) = done_rx.await else {
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                if error.is_none()
                    && had_text
                    && shell.active_profile_id.as_deref() == Some(profile_id.as_str())
                    && shell.blocked_state.action_req.is_current(req_seq)
                    && shell.blocked_steer_input.read(cx).value().trim() == sent_trimmed
                {
                    shell
                        .blocked_steer_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                let notice = error
                    .is_none()
                    .then(|| "일시정지된 티켓의 재실행을 요청했어요.".to_string());
                shell.handle_async_event(
                    ShellAsyncEvent::BlockedActionDone {
                        profile_id,
                        req_seq,
                        notice,
                        error,
                        state,
                    },
                    window,
                    cx,
                );
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn submit_blocked_steer(
        &mut self,
        gid: String,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blocked_state.is_busy() {
            return;
        }
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            self.blocked_state.action_error =
                Some("추가 지시 내용을 입력해 주세요.".to_string());
            self.blocked_state.action_notice = None;
            cx.notify();
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.blocked_state.action_req.begin();
        self.blocked_state.intervention_busy =
            Some(crate::blocked_view::BlockedInterventionKind::Steer);
        self.blocked_state.action_error = None;
        self.blocked_state.action_notice = None;
        let sent_trimmed = trimmed.clone();
        let (done_tx, done_rx) =
            tokio::sync::oneshot::channel::<(
                Option<String>,
                Option<String>,
                Option<Box<DashboardState>>,
            )>();
        self.runtime.spawn(async move {
            let (notice, error) = match client.steer_ticket(&gid, &trimmed).await {
                Ok(resp) => {
                    let msg = match resp.mode.as_deref() {
                        Some("queued") => "추가 지시를 대기열에 등록했어요.",
                        Some("session_resume") => "기존 세션으로 추가 지시를 전달했어요.",
                        Some("handoff") => "새 인계 브리프로 추가 지시를 전달했어요.",
                        _ => "추가 지시를 전달했어요.",
                    };
                    (Some(msg.to_string()), None)
                }
                Err(e) => (None, Some(e.to_string())),
            };
            let state = client.fetch_state().await.ok().map(Box::new);
            let _ = done_tx.send((notice, error, state));
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok((notice, error, state)) = done_rx.await else {
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                if error.is_none()
                    && shell.active_profile_id.as_deref() == Some(profile_id.as_str())
                    && shell.blocked_state.action_req.is_current(req_seq)
                    && shell.blocked_steer_input.read(cx).value().trim() == sent_trimmed
                {
                    shell
                        .blocked_steer_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                shell.handle_async_event(
                    ShellAsyncEvent::BlockedActionDone {
                        profile_id,
                        req_seq,
                        notice,
                        error,
                        state,
                    },
                    window,
                    cx,
                );
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn submit_blocked_switch_agent(
        &mut self,
        gid: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blocked_state.is_busy() {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tool = self.blocked_state.switch_agent_tool.trim().to_string();
        if tool.is_empty() {
            self.blocked_state.action_error =
                Some("교체할 에이전트 도구를 선택해 주세요.".to_string());
            self.blocked_state.action_notice = None;
            cx.notify();
            return;
        }
        let note = self
            .blocked_switch_note_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let req = tp_core::TicketSwitchAgentRequest::new(
            gid,
            tool.clone(),
            self.blocked_state.switch_agent_model.as_deref(),
            self.blocked_state.switch_agent_effort.as_deref(),
            Some(note.as_str()),
        );
        let req_seq = self.blocked_state.action_req.begin();
        self.blocked_state.intervention_busy =
            Some(crate::blocked_view::BlockedInterventionKind::SwitchAgent);
        self.blocked_state.action_error = None;
        self.blocked_state.action_notice = None;
        let sent_note = note;
        let (done_tx, done_rx) =
            tokio::sync::oneshot::channel::<(
                Option<String>,
                Option<String>,
                Option<Box<DashboardState>>,
            )>();
        self.runtime.spawn(async move {
            let (notice, error) = match client.switch_ticket_agent(&req).await {
                Ok(_) => (
                    Some(format!("에이전트를 {tool}(으)로 교체해 재실행했어요.")),
                    None,
                ),
                Err(e) => (None, Some(e.to_string())),
            };
            let state = client.fetch_state().await.ok().map(Box::new);
            let _ = done_tx.send((notice, error, state));
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok((notice, error, state)) = done_rx.await else {
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                if error.is_none()
                    && shell.active_profile_id.as_deref() == Some(profile_id.as_str())
                    && shell.blocked_state.action_req.is_current(req_seq)
                {
                    if shell.blocked_switch_note_input.read(cx).value().trim() == sent_note {
                        shell
                            .blocked_switch_note_input
                            .update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    shell.blocked_state.switch_agent_open = false;
                }
                shell.handle_async_event(
                    ShellAsyncEvent::BlockedActionDone {
                        profile_id,
                        req_seq,
                        notice,
                        error,
                        state,
                    },
                    window,
                    cx,
                );
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn open_board_override_modal(
        &mut self,
        modal: BoardOverrideModal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.board_state.override_modal = Some(modal);
        self.board_override_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn submit_board_override_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(modal) = self.board_state.override_modal.clone() else {
            return;
        };
        let reason = self.board_override_input.read(cx).value().trim().to_string();
        if reason.is_empty() {
            if let Some(m) = self.board_state.override_modal.as_mut() {
                m.error = Some("사유를 입력해 주세요.".to_string());
            }
            cx.notify();
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.board_state.busy_ticket_gid = Some(modal.ticket_gid.clone());
        self.board_state.action_error = None;
        self.board_state.action_notice = None;
        self.board_state.override_modal = None;
        self.board_override_input
            .update(cx, |input, cx| input.set_value("", window, cx));

        let tx = self.event_tx.clone();
        let gid = modal.ticket_gid.clone();
        let kind = modal.kind.clone();
        self.runtime.spawn(async move {
            let (notice, res) = match kind {
                BoardOverrideKind::ReviewOverride { .. } => {
                    let req = ApproveRequest {
                        ticket: gid.clone(),
                        cancel: false,
                        override_checks: None,
                        override_review: Some(reason),
                    };
                    ("사유와 함께 예외 승인했어요.".to_string(), client.approve_ticket(&req).await)
                }
                BoardOverrideKind::CheckIgnore { .. } => (
                    "검사를 무시하고 AI 리뷰로 넘겼어요.".to_string(),
                    client.override_checks(&gid, &reason).await,
                ),
                BoardOverrideKind::CheckOverrideApprove { .. } => {
                    let req = ApproveRequest {
                        ticket: gid.clone(),
                        cancel: false,
                        override_checks: Some(reason),
                        override_review: None,
                    };
                    ("검사 예외와 함께 머지 승인했어요.".to_string(), client.approve_ticket(&req).await)
                }
            };
            let (notice_out, error) = match res {
                Ok(_) => (Some(notice), None),
                Err(e) => (None, Some(e.to_string())),
            };
            let state = client.fetch_state().await.ok().map(Box::new);
            let _ = tx.send(ShellAsyncEvent::BoardActionDone {
                profile_id,
                ticket_gid: Some(gid),
                notice: notice_out,
                error,
                state,
            });
        });
        cx.notify();
    }

    pub(crate) fn open_board_review_modal(
        &mut self,
        ticket_key: String,
        ticket_name: String,
        pr_number: i64,
        pr_url: String,
        summary: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let (profile_id, client) = match self.active_client() {
            Ok(pair) => pair,
            Err(err) => {
                self.board_state.review_modal = Some(BoardReviewModal {
                    ticket_key,
                    ticket_name,
                    pr_number,
                    pr_url,
                    summary,
                    reviews: Vec::new(),
                    loading: false,
                    error: Some(err),
                });
                cx.notify();
                return;
            }
        };
        self.board_state.review_modal = Some(BoardReviewModal {
            ticket_key,
            ticket_name,
            pr_number,
            pr_url: pr_url.clone(),
            summary,
            reviews: Vec::new(),
            loading: true,
            error: None,
        });
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_reviews()
                .await
                .map(|resp| {
                    resp.reviews
                        .into_iter()
                        .filter(|r| r.pr_url == pr_url)
                        .collect::<Vec<_>>()
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::BoardReviewsLoaded {
                profile_id,
                pr_url,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn clear_chat_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_state.conversation_search_query.clear();
        self.chat_state.search_input_sync.clear_pending();
        self.chat_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn close_chat_archive_modal(&mut self, cx: &mut Context<Self>) {
        self.chat_state.archive_modal_open = false;
        self.chat_state.renaming_conversation_id = None;
        self.chat_state.confirm_delete_conversation_id = None;
        cx.notify();
    }

    pub(crate) fn start_chat_rename(
        &mut self,
        conversation_id: String,
        current_title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chat_state.renaming_conversation_id = Some(conversation_id);
        self.chat_state.confirm_delete_conversation_id = None;
        self.chat_rename_input.update(cx, |input, cx| {
            input.set_value(current_title, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn submit_chat_rename(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_state.rename_busy {
            return;
        }
        let Some(cid) = self.chat_state.renaming_conversation_id.clone() else {
            return;
        };
        let title = self.chat_rename_input.read(cx).value().trim().to_string();
        if title.is_empty() {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.chat_state.rename_busy = true;
        let tx = self.event_tx.clone();
        let cid_req = cid.clone();
        let title_req = title.clone();
        self.runtime.spawn(async move {
            let error = client
                .rename_conversation(&cid_req, &title_req)
                .await
                .err()
                .map(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatRenameDone {
                profile_id,
                conversation_id: cid,
                title,
                error,
            });
        });
        cx.notify();
    }

    pub(crate) fn delete_chat_conversation(
        &mut self,
        conversation_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.chat_state.delete_busy {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.chat_state.delete_busy = true;
        let tx = self.event_tx.clone();
        let cid_req = conversation_id.clone();
        self.runtime.spawn(async move {
            let error = client
                .delete_conversation(&cid_req)
                .await
                .err()
                .map(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatDeleteDone {
                profile_id,
                conversation_id,
                error,
            });
        });
        cx.notify();
    }

    pub(crate) fn pick_chat_attachments(&mut self, cx: &mut Context<Self>) {
        self.sync_active_chat_draft_state(cx);
        let target_key = self.current_chat_draft_key();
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
                shell.add_chat_draft_paths_for_key(target_key, paths, cx);
            });
        })
        .detach();
    }

    pub(crate) fn has_blocking_shell_overlay(&self) -> bool {
        self.palette_state.open
            || self.switcher_open
            || self.more_menu_open
            || self.modal.is_some()
            || self.compat_modal_open
    }

    fn can_handle_chat_clipboard_paste(&self) -> bool {
        matches!(self.route, NavRoute::Project { tab: ProjectTab::Chat, .. })
            && !self.has_blocking_shell_overlay()
            && self.chat_state.can_accept_file_drop()
    }

    pub(crate) fn can_handle_chat_file_drop(&self) -> bool {
        self.can_handle_chat_clipboard_paste()
    }

    pub(crate) fn handle_chat_dropped_paths(
        &mut self,
        paths: &ExternalPaths,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_handle_chat_file_drop() {
            return false;
        }
        let files: Vec<PathBuf> = paths.paths().to_vec();
        if files.is_empty() {
            return false;
        }
        self.add_chat_draft_paths(files, cx);
        true
    }

    fn apply_chat_clipboard_item(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let (drafts, paths) = extract_chat_clipboard_attachments(item);
        if drafts.is_empty() && paths.is_empty() {
            return false;
        }
        if !drafts.is_empty() {
            self.append_chat_drafts(drafts, cx);
        }
        if !paths.is_empty() {
            self.add_chat_draft_paths(paths, cx);
        }
        true
    }

    pub(crate) fn handle_chat_clipboard_image_paste(
        &mut self,
        item: &ClipboardItem,
        cx: &mut Context<Self>,
    ) -> bool {
        if !clipboard_has_image(item) {
            return false;
        }
        if self.can_handle_chat_clipboard_paste() {
            let _ = self.apply_chat_clipboard_item(item, cx);
        }
        true
    }

    fn on_paste_chat_clipboard(
        &mut self,
        _: &PasteChatClipboard,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_handle_global_chat_clipboard_paste() {
            let Some(item) = cx.read_from_clipboard() else {
                cx.propagate();
                return;
            };
            if !self.handle_global_chat_clipboard_image_paste(&item, cx) {
                cx.propagate();
            }
            return;
        }
        if !self.can_handle_chat_clipboard_paste() {
            cx.propagate();
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            cx.propagate();
            return;
        };
        if !self.handle_chat_clipboard_image_paste(&item, cx) {
            cx.propagate();
        }
    }

    pub(crate) fn copy_code_block(
        &mut self,
        key: String,
        code: String,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(code));
        let generation = self.copied_code_block.mark(key);
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(
                CODE_BLOCK_COPY_FEEDBACK_SECS,
            ))
            .await;
            let _ = tx.send(ShellAsyncEvent::ClearCopiedCodeBlock(generation));
        });
        cx.notify();
    }

    fn add_chat_draft_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.sync_active_chat_draft_state(cx);
        let target_key = self.current_chat_draft_key();
        self.add_chat_draft_paths_for_key(target_key, paths, cx);
    }

    fn add_chat_draft_paths_for_key(
        &mut self,
        target_key: Option<ChatDraftKey>,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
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
                    if target_key == self.chat_state.active_draft_key {
                        self.chat_state.send_error = Some(format!("{name} 읽기 실패: {err}"));
                        cx.notify();
                    }
                    return;
                }
            }
        }
        self.append_chat_drafts_for_key(target_key, drafts, cx);
    }

    fn append_chat_drafts(&mut self, drafts: Vec<DraftAttachment>, cx: &mut Context<Self>) {
        self.sync_active_chat_draft_state(cx);
        let target_key = self.current_chat_draft_key();
        self.append_chat_drafts_for_key(target_key, drafts, cx);
    }

    fn append_chat_drafts_for_key(
        &mut self,
        target_key: Option<ChatDraftKey>,
        drafts: Vec<DraftAttachment>,
        cx: &mut Context<Self>,
    ) {
        let is_active = target_key == self.chat_state.active_draft_key;
        let existing_attachments = if is_active {
            self.chat_state.draft_attachments.clone()
        } else if let Some(key) = target_key.as_ref() {
            self.chat_state.drafts.draft_or_default(key).attachments
        } else {
            Vec::new()
        };
        let current_sizes: Vec<u64> = existing_attachments
            .iter()
            .map(|d| d.bytes.len() as u64)
            .collect();
        let incoming: Vec<(&str, u64)> = drafts
            .iter()
            .map(|d| (d.name.as_str(), d.bytes.len() as u64))
            .collect();
        if let Err(err) = validate_draft_attachments(&current_sizes, &incoming) {
            if is_active {
                self.chat_state.send_error = Some(err);
                cx.notify();
            }
            return;
        }
        if is_active {
            self.chat_state.send_error = None;
            for d in drafts {
                let preview = if d.is_image {
                    let fmt = image_format_from_mime_or_name(&d.content_type, &d.name);
                    Some(Arc::new(Image::from_bytes(fmt, d.bytes.clone())))
                } else {
                    None
                };
                self.chat_state.draft_images.push(preview);
                self.chat_state.draft_attachments.push(d);
            }
            if let Some(key) = target_key.or_else(|| self.chat_state.active_draft_key.clone()) {
                self.chat_state
                    .drafts
                    .set_attachments(key, self.chat_state.draft_attachments.clone());
            }
        } else if let Some(key) = target_key {
            let mut next = existing_attachments;
            next.extend(drafts);
            self.chat_state.drafts.set_attachments(key, next);
        }
        cx.notify();
    }

    pub(crate) fn remove_chat_draft_attachment(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.chat_state.draft_attachments.len() {
            self.chat_state.draft_attachments.remove(idx);
        }
        if idx < self.chat_state.draft_images.len() {
            self.chat_state.draft_images.remove(idx);
        }
        if let Some(key) = self
            .chat_state
            .active_draft_key
            .clone()
            .or_else(|| self.current_chat_draft_key())
        {
            self.chat_state
                .drafts
                .set_attachments(key, self.chat_state.draft_attachments.clone());
        }
        cx.notify();
    }

    pub(crate) fn fetch_chat_image_attachment(
        &mut self,
        url: String,
        name: String,
        content_type: String,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.chat_state
            .cached_images
            .insert(url.clone(), CachedAttachmentImage::Loading);
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_attachment_bytes(&url, COMPOSER_MAX_FILE_BYTES as usize)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatAttachmentImageLoaded {
                profile_id,
                url,
                name,
                content_type,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn open_chat_image_viewer(
        &mut self,
        target_url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = Vec::new();
        let mut target_idx = 0usize;
        if let Some(thread) = &self.chat_state.thread {
            for msg in &thread.messages {
                for att in &msg.attachments {
                    if att.image
                        && let Some(CachedAttachmentImage::Ready { image, bytes }) =
                            self.chat_state.cached_images.get(&att.url)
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
            self.chat_state.image_viewer = Some(ImageViewerModal::new(items, target_idx));
            self.clear_image_viewer_text_input(window, cx);
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn open_chat_draft_image_viewer(
        &mut self,
        target_draft_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = Vec::new();
        let mut draft_indices = Vec::new();
        let mut target_viewer_idx = 0usize;
        for (idx, draft) in self.chat_state.draft_attachments.iter().enumerate() {
            if !draft.is_image {
                continue;
            }
            let Some(image) = self
                .chat_state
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
                format!("draft://project/{idx}"),
                draft.name.clone(),
                image,
                draft.bytes.clone(),
            ));
        }
        if !items.is_empty() {
            self.chat_state.image_viewer = Some(ImageViewerModal::new_draft_editor(
                items,
                target_viewer_idx,
                draft_indices,
            ));
            self.clear_image_viewer_text_input(window, cx);
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    fn append_chat_draft_attachment_checked(
        &mut self,
        draft: DraftAttachment,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.sync_active_chat_draft_state(cx);
        let target_key = self.current_chat_draft_key();
        let current_sizes: Vec<u64> = self
            .chat_state
            .draft_attachments
            .iter()
            .map(|d| d.bytes.len() as u64)
            .collect();
        validate_draft_attachments(
            &current_sizes,
            &[(draft.name.as_str(), draft.bytes.len() as u64)],
        )?;
        self.chat_state.send_error = None;
        let preview = if draft.is_image {
            let fmt = image_format_from_mime_or_name(&draft.content_type, &draft.name);
            Some(Arc::new(Image::from_bytes(fmt, draft.bytes.clone())))
        } else {
            None
        };
        self.chat_state.draft_images.push(preview);
        self.chat_state.draft_attachments.push(draft);
        if let Some(key) = target_key.or_else(|| self.chat_state.active_draft_key.clone()) {
            self.chat_state
                .drafts
                .set_attachments(key, self.chat_state.draft_attachments.clone());
        }
        cx.notify();
        Ok(())
    }

    fn replace_chat_draft_attachment_checked(
        &mut self,
        draft_idx: usize,
        draft: DraftAttachment,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.sync_active_chat_draft_state(cx);
        let target_key = self.current_chat_draft_key();
        let current_sizes: Vec<u64> = self
            .chat_state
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
        self.chat_state.send_error = None;
        let preview = if draft.is_image {
            let fmt = image_format_from_mime_or_name(&draft.content_type, &draft.name);
            Some(Arc::new(Image::from_bytes(fmt, draft.bytes.clone())))
        } else {
            None
        };
        self.chat_state.draft_attachments[draft_idx] = draft;
        if draft_idx < self.chat_state.draft_images.len() {
            self.chat_state.draft_images[draft_idx] = preview;
        } else {
            self.chat_state.draft_images =
                crate::chat_view::build_draft_images(&self.chat_state.draft_attachments);
        }
        if let Some(key) = target_key.or_else(|| self.chat_state.active_draft_key.clone()) {
            self.chat_state
                .drafts
                .set_attachments(key, self.chat_state.draft_attachments.clone());
        }
        cx.notify();
        Ok(())
    }

    fn active_image_viewer_target(&self) -> Option<ImageViewerTarget> {
        if self.chat_state.image_viewer.is_some() {
            Some(ImageViewerTarget::ProjectChat)
        } else if self.global_chat_state.image_viewer.is_some() {
            Some(ImageViewerTarget::GlobalChat)
        } else {
            None
        }
    }

    fn image_viewer_attach_disabled_reason(&self, target: ImageViewerTarget) -> Option<&'static str> {
        match target {
            ImageViewerTarget::ProjectChat => self.chat_state.image_attach_disabled_reason(),
            ImageViewerTarget::GlobalChat => self.global_chat_state.image_attach_disabled_reason(),
        }
    }

    fn image_viewer_slot_mut(
        &mut self,
        target: ImageViewerTarget,
    ) -> &mut Option<ImageViewerModal> {
        match target {
            ImageViewerTarget::ProjectChat => &mut self.chat_state.image_viewer,
            ImageViewerTarget::GlobalChat => &mut self.global_chat_state.image_viewer,
        }
    }

    pub(crate) fn image_viewer_ref(
        &self,
        target: ImageViewerTarget,
    ) -> Option<&ImageViewerModal> {
        match target {
            ImageViewerTarget::ProjectChat => self.chat_state.image_viewer.as_ref(),
            ImageViewerTarget::GlobalChat => self.global_chat_state.image_viewer.as_ref(),
        }
    }

    pub(crate) fn clear_image_viewer_text_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.image_viewer_text_input_sync.clear_pending();
        self.image_viewer_text_input_sync.begin_sync();
        self.image_viewer_text_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.image_viewer_text_input_sync.end_sync();
    }

    pub(crate) fn close_image_viewer(
        &mut self,
        target: ImageViewerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        *self.image_viewer_slot_mut(target) = None;
        self.clear_image_viewer_text_input(window, cx);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn guard_unsaved_image_viewer_navigation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = self.active_image_viewer_target() else {
            return false;
        };
        let outcome =
            try_guard_unsaved_image_viewer_modal(self.image_viewer_slot_mut(target).as_mut());
        if !outcome.blocked {
            return false;
        }
        if outcome.dropped_text_draft {
            self.clear_image_viewer_text_input(window, cx);
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
        true
    }

    pub(crate) fn guard_unsaved_image_viewer_navigation_without_window(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = self.active_image_viewer_target() else {
            return false;
        };
        let outcome =
            try_guard_unsaved_image_viewer_modal(self.image_viewer_slot_mut(target).as_mut());
        if !outcome.blocked {
            return false;
        }
        if outcome.dropped_text_draft {
            self.image_viewer_text_input_sync.mark_pending();
            self.needs_root_focus = true;
        }
        cx.notify();
        true
    }

    pub(crate) fn request_close_image_viewer(
        &mut self,
        target: ImageViewerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_text_draft = self
            .image_viewer_ref(target)
            .is_some_and(|m| m.text_draft.is_some());
        let should_close = match self.image_viewer_slot_mut(target).as_mut() {
            Some(modal) => modal.request_close(),
            None => return,
        };
        if should_close {
            self.close_image_viewer(target, window, cx);
        } else {
            let dropped_text_draft = had_text_draft
                && self
                    .image_viewer_ref(target)
                    .is_some_and(|m| m.text_draft.is_none());
            if dropped_text_draft {
                self.clear_image_viewer_text_input(window, cx);
                window.focus(&self.focus_handle, cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn request_step_image_viewer_index(
        &mut self,
        target: ImageViewerTarget,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_text_draft = self
            .image_viewer_ref(target)
            .is_some_and(|m| m.text_draft.is_some());
        let mut switched_cleanly = false;
        let changed = if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            let prev_idx = modal.index;
            let changed = modal.request_step_index(delta);
            switched_cleanly = modal.index != prev_idx;
            changed
        } else {
            false
        };
        let dropped_text_draft = had_text_draft
            && self
                .image_viewer_ref(target)
                .is_some_and(|m| m.text_draft.is_none());
        if switched_cleanly || dropped_text_draft {
            self.clear_image_viewer_text_input(window, cx);
            window.focus(&self.focus_handle, cx);
        }
        if changed {
            cx.notify();
        }
    }

    pub(crate) fn confirm_image_viewer_discard(
        &mut self,
        target: ImageViewerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let outcome = self
            .image_viewer_slot_mut(target)
            .as_mut()
            .and_then(|modal| modal.confirm_discard_pending());
        match outcome {
            Some(PendingViewerAction::Close) => self.close_image_viewer(target, window, cx),
            Some(PendingViewerAction::SwitchIndex(_)) => {
                self.clear_image_viewer_text_input(window, cx);
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
            None => {}
        }
    }

    pub(crate) fn cancel_image_viewer_pending_action(
        &mut self,
        target: ImageViewerTarget,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut()
            && modal.cancel_pending_action()
        {
            cx.notify();
        }
    }

    pub(crate) fn select_image_viewer_tool(
        &mut self,
        target: ImageViewerTarget,
        tool: AnnotationTool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_text_draft = self
            .image_viewer_ref(target)
            .is_some_and(|m| m.text_draft.is_some());
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            modal.select_tool(tool);
        }
        if had_text_draft {
            self.clear_image_viewer_text_input(window, cx);
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    pub(crate) fn set_image_viewer_color(
        &mut self,
        target: ImageViewerTarget,
        color_id: AnnotationColorId,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            modal.set_color(color_id);
            cx.notify();
        }
    }

    pub(crate) fn set_image_viewer_stroke_size(
        &mut self,
        target: ImageViewerTarget,
        size: AnnotationSize,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            modal.set_stroke_size(size);
            cx.notify();
        }
    }

    pub(crate) fn undo_image_viewer_annotation(
        &mut self,
        target: ImageViewerTarget,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut()
            && modal.undo_last()
        {
            cx.notify();
        }
    }

    pub(crate) fn clear_image_viewer_annotations(
        &mut self,
        target: ImageViewerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            modal.clear_editing_state();
            self.clear_image_viewer_text_input(window, cx);
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn update_active_image_viewer_text_draft(
        &mut self,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.active_image_viewer_target() else {
            return;
        };
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut()
            && modal.update_text_draft(text)
        {
            cx.notify();
        }
    }

    pub(crate) fn commit_active_image_viewer_text_draft(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.active_image_viewer_target() {
            self.commit_image_viewer_text_draft(target, window, cx);
        }
    }

    pub(crate) fn commit_image_viewer_text_draft(
        &mut self,
        target: ImageViewerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            modal.commit_text_draft();
            self.clear_image_viewer_text_input(window, cx);
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn cancel_image_viewer_text_draft(
        &mut self,
        target: ImageViewerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut()
            && modal.cancel_text_draft()
        {
            self.clear_image_viewer_text_input(window, cx);
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn handle_image_viewer_stage_mouse_down(
        &mut self,
        target: ImageViewerTarget,
        window_pos: ViewerPoint,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let fallback = ViewerSize::new(f32::from(vp.width), f32::from(vp.height));
        let tool = match self.image_viewer_ref(target) {
            Some(modal) => modal.tool,
            None => return,
        };
        match tool {
            AnnotationTool::None => {
                if click_count >= 2 {
                    self.toggle_image_viewer_double_click(target, window_pos, window, cx);
                } else {
                    self.begin_image_viewer_drag(target, window_pos, window, cx);
                }
            }
            AnnotationTool::Text => {
                let in_image = self
                    .image_viewer_ref(target)
                    .is_some_and(|m| m.window_point_in_image(window_pos, fallback));
                if !in_image {
                    self.commit_image_viewer_text_draft(target, window, cx);
                    return;
                }
                let created = if let Some(modal) = self.image_viewer_slot_mut(target).as_mut()
                    && let Some(nat_pt) = modal.window_point_to_natural(window_pos, fallback)
                {
                    modal.begin_text_draft(nat_pt).is_some()
                } else {
                    false
                };
                if created {
                    self.image_viewer_text_input_sync.clear_pending();
                    self.image_viewer_text_input_sync.begin_sync();
                    self.image_viewer_text_input.update(cx, |input, cx| {
                        input.set_value("", window, cx);
                        input.focus(window, cx);
                    });
                    self.image_viewer_text_input_sync.end_sync();
                    cx.notify();
                }
            }
            AnnotationTool::Pen | AnnotationTool::Arrow => {
                let in_image = self
                    .image_viewer_ref(target)
                    .is_some_and(|m| m.window_point_in_image(window_pos, fallback));
                if !in_image {
                    return;
                }
                if let Some(modal) = self.image_viewer_slot_mut(target).as_mut()
                    && let Some(nat_pt) = modal.window_point_to_natural(window_pos, fallback)
                    && modal.begin_stroke(nat_pt)
                {
                    cx.notify();
                }
            }
        }
    }

    pub(crate) fn move_image_viewer_pointer(
        &mut self,
        target: ImageViewerTarget,
        window_pos: ViewerPoint,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let fallback = ViewerSize::new(f32::from(vp.width), f32::from(vp.height));
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            if modal.live_draft.is_some() {
                if let Some(nat_pt) = modal.window_point_to_natural(window_pos, fallback)
                    && modal.move_stroke(nat_pt)
                {
                    cx.notify();
                }
                return;
            }
            let stage = modal.effective_stage_size(fallback);
            if modal.move_drag(window_pos, stage) {
                cx.notify();
            }
        }
    }

    pub(crate) fn end_image_viewer_pointer(
        &mut self,
        target: ImageViewerTarget,
        window_pos: Option<ViewerPoint>,
        commit: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let fallback = ViewerSize::new(f32::from(vp.width), f32::from(vp.height));
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            if modal.live_draft.is_some() {
                let nat_pt =
                    window_pos.and_then(|pos| modal.window_point_to_natural(pos, fallback));
                if modal.finish_stroke(nat_pt, commit) {
                    cx.notify();
                }
                return;
            }
            if modal.end_drag() {
                cx.notify();
            }
        }
    }

    pub(crate) fn apply_image_viewer_annotations(
        &mut self,
        target: ImageViewerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(reason) = self.image_viewer_attach_disabled_reason(target) {
            if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
                modal.action_error = Some(reason.to_string());
                cx.notify();
            }
            return;
        }

        let palette = TpTheme::global(cx).palette;
        let export_prep = {
            let Some(modal) = self.image_viewer_slot_mut(target).as_mut() else {
                return;
            };
            if modal.has_text_draft_content() {
                modal.commit_text_draft();
            } else {
                modal.cancel_text_draft();
            }
            if modal.annotations.is_empty() {
                return;
            }
            let Some(entry) = modal.current_entry() else {
                modal.action_error = Some("편집할 이미지를 찾지 못했어요.".to_string());
                cx.notify();
                return;
            };
            if entry.natural_size.is_none() {
                modal.action_error = Some("이미지 크기를 확인할 수 없어요.".to_string());
                cx.notify();
                return;
            }
            (
                entry.image.format,
                entry.bytes.clone(),
                entry.name.clone(),
                modal.annotations.clone(),
                modal.apply_mode.clone(),
                modal.index,
            )
        };

        self.clear_image_viewer_text_input(window, cx);

        let (format, bytes, name, annotations, apply_mode, viewer_idx) = export_prep;
        let png_bytes = match composite_annotated_png(format, &bytes, &annotations, &palette) {
            Ok(out) => out,
            Err(err) => {
                if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
                    modal.action_error = Some(err);
                    cx.notify();
                }
                return;
            }
        };

        let draft = DraftAttachment {
            name: annotated_file_name(&name),
            content_type: "image/png".to_string(),
            bytes: png_bytes,
            is_image: true,
        };

        let attach_res = match (&apply_mode, target) {
            (ImageViewerApplyMode::AttachToChat, ImageViewerTarget::ProjectChat) => {
                self.append_chat_draft_attachment_checked(draft, cx)
            }
            (ImageViewerApplyMode::AttachToChat, ImageViewerTarget::GlobalChat) => {
                self.append_global_chat_draft_attachment_checked(draft, cx)
            }
            (ImageViewerApplyMode::ReplaceDraft { .. }, ImageViewerTarget::ProjectChat) => {
                match apply_mode.draft_index_for(viewer_idx) {
                    Some(draft_idx) => {
                        self.replace_chat_draft_attachment_checked(draft_idx, draft, cx)
                    }
                    None => Err("대상 첨부를 찾을 수 없어요".to_string()),
                }
            }
            (ImageViewerApplyMode::ReplaceDraft { .. }, ImageViewerTarget::GlobalChat) => {
                match apply_mode.draft_index_for(viewer_idx) {
                    Some(draft_idx) => {
                        self.replace_global_chat_draft_attachment_checked(draft_idx, draft, cx)
                    }
                    None => Err("대상 첨부를 찾을 수 없어요".to_string()),
                }
            }
        };

        match attach_res {
            Ok(()) => self.close_image_viewer(target, window, cx),
            Err(err) => {
                if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
                    modal.action_error = Some(err);
                    cx.notify();
                }
            }
        }
    }

    pub(crate) fn reset_image_viewer_zoom(
        &mut self,
        target: ImageViewerTarget,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            modal.reset_view();
            cx.notify();
        }
    }

    pub(crate) fn zoom_image_viewer_step(
        &mut self,
        target: ImageViewerTarget,
        direction: i32,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let fallback = ViewerSize::new(f32::from(vp.width), f32::from(vp.height));
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            let stage = modal.effective_stage_size(fallback);
            if modal.zoom_step(direction, stage) {
                cx.notify();
            }
        }
    }

    pub(crate) fn zoom_image_viewer_wheel(
        &mut self,
        target: ImageViewerTarget,
        delta_y: f32,
        window_pos: ViewerPoint,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let fallback = ViewerSize::new(f32::from(vp.width), f32::from(vp.height));
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            let stage = modal.effective_stage_size(fallback);
            let fit = modal.fit_scale_for_stage(stage);
            let cur = modal.effective_scale(fit);
            let next = wheel_zoom(cur, delta_y, fit);
            let pointer = modal.pointer_from_stage_center(window_pos);
            if modal.zoom_to_scale_around(next, window_pos, pointer, stage) {
                cx.notify();
            }
        }
    }

    pub(crate) fn zoom_image_viewer_pinch(
        &mut self,
        target: ImageViewerTarget,
        pinch_delta: f32,
        window_pos: ViewerPoint,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let fallback = ViewerSize::new(f32::from(vp.width), f32::from(vp.height));
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            let stage = modal.effective_stage_size(fallback);
            let fit = modal.fit_scale_for_stage(stage);
            let cur = modal.effective_scale(fit);
            let next = pinch_zoom(cur, pinch_delta, fit);
            let pointer = modal.pointer_from_stage_center(window_pos);
            if modal.zoom_to_scale_around(next, window_pos, pointer, stage) {
                cx.notify();
            }
        }
    }

    pub(crate) fn toggle_image_viewer_double_click(
        &mut self,
        target: ImageViewerTarget,
        window_pos: ViewerPoint,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let fallback = ViewerSize::new(f32::from(vp.width), f32::from(vp.height));
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            let stage = modal.effective_stage_size(fallback);
            let pointer = modal.pointer_from_stage_center(window_pos);
            modal.toggle_double_click_zoom(window_pos, pointer, stage);
            cx.notify();
        }
    }

    pub(crate) fn begin_image_viewer_drag(
        &mut self,
        target: ImageViewerTarget,
        window_pos: ViewerPoint,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let fallback = ViewerSize::new(f32::from(vp.width), f32::from(vp.height));
        if let Some(modal) = self.image_viewer_slot_mut(target).as_mut() {
            let stage = modal.effective_stage_size(fallback);
            if modal.begin_drag(window_pos, stage) {
                cx.notify();
            }
        }
    }

    pub(crate) fn copy_image_viewer_current(
        &mut self,
        target: ImageViewerTarget,
        cx: &mut Context<Self>,
    ) {
        let Some(modal) = self.image_viewer_slot_mut(target).as_mut() else {
            return;
        };
        let Some(entry) = modal.current_entry() else {
            modal.set_copy_error("복사할 이미지가 없어요".to_string());
            cx.notify();
            return;
        };
        match prepare_clipboard_image_png(entry.image.format, &entry.bytes) {
            Ok(png_bytes) => {
                let clip_image = Image::from_bytes(ImageFormat::Png, png_bytes);
                cx.write_to_clipboard(ClipboardItem::new_image(&clip_image));
                let generation = modal.mark_copied();
                let tx = self.event_tx.clone();
                self.runtime.spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(
                        IMAGE_VIEWER_COPY_FEEDBACK_SECS,
                    ))
                    .await;
                    let _ = tx.send(ShellAsyncEvent::ClearImageViewerCopyFeedback {
                        target,
                        generation,
                    });
                });
            }
            Err(err) => {
                modal.set_copy_error(err);
            }
        }
        cx.notify();
    }

    pub(crate) fn handle_image_viewer_key_action(
        &mut self,
        target: ImageViewerTarget,
        action: ImageViewerKeyAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ImageViewerKeyAction::Close => self.request_close_image_viewer(target, window, cx),
            ImageViewerKeyAction::CancelTextDraft => {
                self.cancel_image_viewer_text_draft(target, window, cx)
            }
            ImageViewerKeyAction::PrevImage => {
                self.request_step_image_viewer_index(target, -1, window, cx)
            }
            ImageViewerKeyAction::NextImage => {
                self.request_step_image_viewer_index(target, 1, window, cx)
            }
            ImageViewerKeyAction::ZoomIn => self.zoom_image_viewer_step(target, 1, window, cx),
            ImageViewerKeyAction::ZoomOut => self.zoom_image_viewer_step(target, -1, window, cx),
            ImageViewerKeyAction::ZoomReset => self.reset_image_viewer_zoom(target, cx),
            ImageViewerKeyAction::CopyImage => self.copy_image_viewer_current(target, cx),
            ImageViewerKeyAction::Undo => self.undo_image_viewer_annotation(target, cx),
        }
    }

    pub(crate) fn toggle_chat_artifact_code(&mut self, url: String, cx: &mut Context<Self>) {
        if self.chat_state.expanded_artifact_code.remove(&url) {
            cx.notify();
            return;
        }
        self.chat_state.expanded_artifact_code.insert(url.clone());
        if !matches!(
            self.chat_state.cached_artifacts.get(&url),
            Some(CachedArtifactSource::Ready(_) | CachedArtifactSource::Loading)
        ) {
            let Ok((profile_id, client)) = self.active_client() else {
                cx.notify();
                return;
            };
            self.chat_state
                .cached_artifacts
                .insert(url.clone(), CachedArtifactSource::Loading);
            let tx = self.event_tx.clone();
            self.runtime.spawn(async move {
                let result = client
                    .fetch_attachment_bytes(&url, HTML_ARTIFACT_MAX_BYTES as usize)
                    .await
                    .map_err(|e| e.to_string())
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
                let _ = tx.send(ShellAsyncEvent::ChatArtifactSourceLoaded {
                    profile_id,
                    url,
                    result,
                });
            });
        }
        cx.notify();
    }

    pub(crate) fn fetch_chat_svg_preview(
        &mut self,
        url: String,
        advertised_size: u64,
        cx: &mut Context<Self>,
    ) {
        if advertised_size > SVG_PREVIEW_MAX_INPUT_BYTES as u64 {
            self.chat_state.cached_svg_previews.insert(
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
        self.chat_state
            .cached_svg_previews
            .insert(url.clone(), CachedSvgPreview::Loading);
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            match client
                .fetch_attachment_bytes(&url, SVG_PREVIEW_MAX_INPUT_BYTES)
                .await
            {
                Ok(bytes) => {
                    let source = Some(String::from_utf8_lossy(&bytes).into_owned());
                    let result = tokio::task::spawn_blocking(move || rasterize_svg_preview(&bytes))
                        .await
                        .unwrap_or_else(|err| Err(format!("SVG 렌더 작업 실패: {err}")));
                    let _ = tx.send(ShellAsyncEvent::ChatSvgPreviewLoaded {
                        profile_id,
                        url,
                        source,
                        result,
                    });
                }
                Err(err) => {
                    let _ = tx.send(ShellAsyncEvent::ChatSvgPreviewLoaded {
                        profile_id,
                        url,
                        source: None,
                        result: Err(err.to_string()),
                    });
                }
            }
        });
        cx.notify();
    }

    /// Open a full-size view for an HTML/SVG artifact attachment in the sandboxed
    /// in-app WebView viewer, automatically falling back to the external OS browser
    /// when a native WebView runtime is unavailable or fails to initialize.
    pub(crate) fn open_chat_artifact_full_view(
        &mut self,
        url: String,
        name: String,
        kind: HtmlArtifactKind,
        advertised_size: u64,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = validate_artifact_preview_size(advertised_size) {
            self.chat_state.send_error = Some(err);
            cx.notify();
            return;
        }
        match plan_in_app_artifact_preview(is_webview_runtime_available()) {
            Ok(plan) => {
                self.start_chat_artifact_preview(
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
                self.chat_state.send_error = Some(err);
                cx.notify();
            }
        }
    }

    pub(crate) fn preview_chat_artifact_in_browser(
        &mut self,
        url: String,
        name: String,
        kind: HtmlArtifactKind,
        advertised_size: u64,
        cx: &mut Context<Self>,
    ) {
        self.start_chat_artifact_preview(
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
    fn start_chat_artifact_preview(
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
            self.chat_state.send_error = Some(err);
            cx.notify();
            return;
        }
        let cached_src = match self.chat_state.cached_artifacts.get(&url) {
            Some(CachedArtifactSource::Ready(s)) => Some(s.clone()),
            _ => None,
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let conversation_id = self.chat_state.selected_conversation_id.clone();
        let req_seq = self
            .chat_state
            .begin_artifact_preview_request(&url, loading_target);
        self.webview_preview.cancel_pending_open();
        self.chat_state.send_error = None;

        if let Some(source) = cached_src {
            match mode {
                ArtifactPreviewMode::InAppWebView => {
                    self.open_loaded_artifact_in_webview(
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
                    self.spawn_artifact_browser_preview_file(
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
            let _ = tx.send(ShellAsyncEvent::ChatArtifactPreviewContentLoaded {
                profile_id,
                conversation_id,
                req_seq,
                url,
                name,
                kind,
                mode,
                fallback_notice,
                result,
            });
        });
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn open_loaded_artifact_in_webview(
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
                if !shell.chat_state.is_artifact_preview_request_current(
                    shell.active_profile_id.as_deref(),
                    &profile_id,
                    conversation_id.as_deref(),
                    req_seq,
                ) {
                    return;
                }
                match resolve_webview_open_outcome(open_res) {
                    WebViewOpenOutcome::Opened => {
                        shell.chat_state.finish_artifact_preview_request(req_seq);
                        cx.notify();
                    }
                    WebViewOpenOutcome::FallbackToExternalBrowser { notice } => {
                        shell.spawn_artifact_browser_preview_file(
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
                        shell.chat_state.finish_artifact_preview_request(req_seq);
                        shell.chat_state.send_error = Some(err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_artifact_browser_preview_file(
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
            let _ = tx.send(ShellAsyncEvent::ChatArtifactBrowserPreviewReady {
                profile_id,
                conversation_id,
                req_seq,
                fallback_notice,
                result,
            });
        });
    }

    pub(crate) fn download_chat_attachment(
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
                match client
                    .fetch_attachment_bytes(&url, COMPOSER_MAX_FILE_BYTES as usize)
                    .await
                {
                    Ok(bytes) => match std::fs::write(&dest_path, &bytes) {
                        Ok(()) => {
                            let _ = tx.send(ShellAsyncEvent::ChatAttachmentNotice {
                                profile_id,
                                target: ImageViewerTarget::ProjectChat,
                                notice: format!("저장됨: {}", dest_path.display()),
                            });
                        }
                        Err(err) => {
                            let _ = tx.send(ShellAsyncEvent::ChatAttachmentError {
                                profile_id,
                                target: ImageViewerTarget::ProjectChat,
                                error: format!("파일 저장 실패: {err}"),
                            });
                        }
                    },
                    Err(err) => {
                        let _ = tx.send(ShellAsyncEvent::ChatAttachmentError {
                            profile_id,
                            target: ImageViewerTarget::ProjectChat,
                            error: format!("파일 다운로드 실패: {err}"),
                        });
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn save_bytes_with_prompt(
        &mut self,
        target: ImageViewerTarget,
        name: String,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        let Some(profile_id) = self.active_profile_id.clone() else {
            return;
        };
        let dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        let tx = self.event_tx.clone();
        cx.spawn(async move |_, _| {
            let Ok(Ok(Some(dest_path))) = rx.await else {
                return;
            };
            match std::fs::write(&dest_path, &bytes) {
                Ok(()) => {
                    let _ = tx.send(ShellAsyncEvent::ChatAttachmentNotice {
                        profile_id,
                        target,
                        notice: format!("저장됨: {}", dest_path.display()),
                    });
                }
                Err(err) => {
                    let _ = tx.send(ShellAsyncEvent::ChatAttachmentError {
                        profile_id,
                        target,
                        error: format!("파일 저장 실패: {err}"),
                    });
                }
            }
        })
        .detach();
    }

    // ------------------------------------------------------------ Context Menu Actions

    pub(crate) fn open_context_menu(
        &mut self,
        position: Point<Pixels>,
        items: Vec<ContextMenuItem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu
            .open_at(position, window.viewport_size(), items);
        cx.notify();
    }

    pub(crate) fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.close() {
            cx.notify();
        }
    }

    fn text_input_capabilities_and_focus(
        &self,
        target: &TextInputTarget,
        cx: &App,
    ) -> Option<(TextInputContextMenuCapabilities, FocusHandle)> {
        macro_rules! read_caps {
            ($entity:expr) => {{
                let state = $entity.read(cx);
                let raw = state.context_menu_capabilities();
                let caps = TextInputContextMenuCapabilities {
                    editable: raw.is_editable(),
                    has_selection: raw.has_selection(),
                    has_text: !state.value().is_empty(),
                    masked: raw.is_masked(),
                };
                Some((caps, state.focus_handle(cx)))
            }};
        }

        match target {
            TextInputTarget::ChatComposer => read_caps!(self.chat_composer_input),
            TextInputTarget::ChatBtwComposer => read_caps!(self.chat_btw_input),
            TextInputTarget::ChatMemory => read_caps!(self.chat_memory_input),
            TextInputTarget::ChatRename => read_caps!(self.chat_rename_input),
            TextInputTarget::ChatSearch => read_caps!(self.chat_search_input),
            TextInputTarget::ChatFtsSearch => read_caps!(self.chat_fts_search_input),
            TextInputTarget::GlobalChatComposer => read_caps!(self.global_chat_composer_input),
            TextInputTarget::GlobalChatRename => read_caps!(self.global_chat_rename_input),
            TextInputTarget::BoardReply => read_caps!(self.board_reply_input),
            TextInputTarget::BoardOverride => read_caps!(self.board_override_input),
            TextInputTarget::BlockedReply => read_caps!(self.blocked_reply_input),
            TextInputTarget::BlockedSteer => read_caps!(self.blocked_steer_input),
            TextInputTarget::BlockedSwitchNote => read_caps!(self.blocked_switch_note_input),
            TextInputTarget::CommandPalette => read_caps!(self.palette_input),
            TextInputTarget::TicketsSearch => read_caps!(self.tickets_search_input),
            TextInputTarget::ProfileUrl => read_caps!(self.url_input),
            TextInputTarget::ProfileName => read_caps!(self.name_input),
            TextInputTarget::ClarifyCustom {
                target,
                card_key,
                q_idx,
            } => {
                let ui = match target {
                    crate::clarify_card::ClarifyTarget::ProjectChat => &self.chat_state.clarify_ui,
                    crate::clarify_card::ClarifyTarget::GlobalChat => {
                        &self.global_chat_state.clarify_ui
                    }
                };
                let (entity, _) = ui.custom_inputs.get(&(card_key.clone(), *q_idx))?;
                read_caps!(entity)
            }
        }
    }

    pub(crate) fn open_text_input_context_menu(
        &mut self,
        target: TextInputTarget,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some((caps, _)) = self.text_input_capabilities_and_focus(&target, cx) else {
            return;
        };
        let items = build_text_input_menu_items(caps, target, cfg!(target_os = "macos"));
        self.open_context_menu(position, items, window, cx);
    }

    fn active_chat_attachment_target(&self) -> ImageViewerTarget {
        resolve_chat_attachment_target(
            self.chat_state.image_viewer.is_some(),
            self.global_chat_state.image_viewer.is_some(),
            &self.route,
        )
    }

    fn cached_attachment_bytes(&self, target: ImageViewerTarget, url: &str) -> Option<&[u8]> {
        cached_attachment_bytes_for_target(target, url, &self.chat_state, &self.global_chat_state)
    }

    pub(crate) fn copy_chat_image_to_clipboard(
        &mut self,
        target: ImageViewerTarget,
        url: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(image) = cached_attachment_image_for_target(
            target,
            url,
            &self.chat_state,
            &self.global_chat_state,
        ) {
            cx.write_to_clipboard(ClipboardItem::new_image(image.as_ref()));
            set_attachment_notice_for_target(
                target,
                "사진을 클립보드에 복사했어요.".to_string(),
                &mut self.chat_state,
                &mut self.global_chat_state,
            );
            cx.notify();
        }
    }

    pub(crate) fn open_chat_attachment_external(
        &mut self,
        target: ImageViewerTarget,
        url: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(bytes) = self.cached_attachment_bytes(target, &url) {
            match write_temp_attachment_file(&name, bytes) {
                Ok(path) => cx.open_with_system(&path),
                Err(err) => {
                    set_attachment_error_for_target(
                        target,
                        err,
                        &mut self.chat_state,
                        &mut self.global_chat_state,
                    );
                    cx.notify();
                }
            }
            return;
        }
        if url.trim().is_empty() {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = match client
                .fetch_attachment_bytes(&url, COMPOSER_MAX_FILE_BYTES as usize)
                .await
            {
                Ok(bytes) => write_temp_attachment_file(&name, &bytes),
                Err(err) => Err(format!("첨부 파일 열기 실패: {err}")),
            };
            let _ = tx.send(ShellAsyncEvent::ChatAttachmentExternalOpenReady {
                profile_id,
                target,
                result,
            });
        });
    }

    pub(crate) fn execute_context_menu_action(
        &mut self,
        action: ContextMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ContextMenuAction::CopyText { text, notice } => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                if let Some(msg) = notice {
                    match copy_text_notice_slot(&self.route) {
                        Some(CopyTextNoticeSlot::Board) => {
                            self.board_state.action_notice = Some(msg);
                        }
                        Some(CopyTextNoticeSlot::Tickets) => {
                            self.tickets_state.action_notice = Some(msg);
                        }
                        Some(CopyTextNoticeSlot::Milestones) => {
                            self.milestones_state.action_notice = Some(msg);
                        }
                        Some(CopyTextNoticeSlot::Release) => {
                            self.release_state.action_notice = Some(msg);
                        }
                        Some(CopyTextNoticeSlot::GlobalChat) => {
                            self.global_chat_state.attachment_notice = Some(msg);
                        }
                        Some(CopyTextNoticeSlot::ProjectChat) => {
                            self.chat_state.attachment_notice = Some(msg);
                        }
                        None => {}
                    }
                    cx.notify();
                }
            }
            ContextMenuAction::OpenUrl { url } => {
                if !url.trim().is_empty() {
                    cx.open_url(&url);
                }
            }
            ContextMenuAction::CopyCodeBlock { copy_key, code } => {
                if let Some(key) = copy_key {
                    self.copy_code_block(key, code, cx);
                } else {
                    cx.write_to_clipboard(ClipboardItem::new_string(code));
                }
            }
            ContextMenuAction::AskBtwFromMessage => {
                self.open_btw_panel(window, cx);
            }
            ContextMenuAction::OpenImageViewer { url } => {
                match self.active_chat_attachment_target() {
                    ImageViewerTarget::ProjectChat => {
                        self.open_chat_image_viewer(&url, window, cx);
                    }
                    ImageViewerTarget::GlobalChat => {
                        self.open_global_chat_image_viewer(&url, window, cx);
                    }
                }
            }
            ContextMenuAction::CopyImageToClipboard { url } => {
                let target = self.active_chat_attachment_target();
                self.copy_chat_image_to_clipboard(target, &url, cx);
            }
            ContextMenuAction::DownloadAttachment { url, name } => {
                let target = self.active_chat_attachment_target();
                if let Some(bytes) = self.cached_attachment_bytes(target, &url) {
                    let bytes = bytes.to_vec();
                    self.save_bytes_with_prompt(target, name, bytes, cx);
                } else if !url.trim().is_empty() {
                    match target {
                        ImageViewerTarget::ProjectChat => {
                            self.download_chat_attachment(url, name, cx);
                        }
                        ImageViewerTarget::GlobalChat => {
                            self.download_global_chat_attachment(url, name, cx);
                        }
                    }
                }
            }
            ContextMenuAction::OpenAttachmentExternal { url, name } => {
                let target = self.active_chat_attachment_target();
                self.open_chat_attachment_external(target, url, name, cx);
            }
            ContextMenuAction::OpenArtifactFullView {
                url,
                name,
                kind,
                size,
            } => match self.active_chat_attachment_target() {
                ImageViewerTarget::ProjectChat => {
                    self.open_chat_artifact_full_view(url, name, kind, size, cx);
                }
                ImageViewerTarget::GlobalChat => {
                    self.open_global_chat_artifact_full_view(url, name, kind, size, cx);
                }
            },
            ContextMenuAction::OpenArtifactInBrowser {
                url,
                name,
                kind,
                size,
            } => match self.active_chat_attachment_target() {
                ImageViewerTarget::ProjectChat => {
                    self.preview_chat_artifact_in_browser(url, name, kind, size, cx);
                }
                ImageViewerTarget::GlobalChat => {
                    self.preview_global_chat_artifact_in_browser(url, name, kind, size, cx);
                }
            },
            ContextMenuAction::RenameChatArchive {
                conversation_id,
                current_title,
            } => {
                self.start_chat_rename(conversation_id, current_title, window, cx);
            }
            ContextMenuAction::DeleteChatArchive { conversation_id } => {
                self.chat_state.renaming_conversation_id = None;
                self.chat_state.confirm_delete_conversation_id = Some(conversation_id);
                cx.notify();
            }
            ContextMenuAction::RenameGlobalChat {
                conversation_id,
                current_title,
            } => {
                self.select_global_chat_conversation(conversation_id.clone(), cx);
                self.start_global_chat_rename(conversation_id, current_title, window, cx);
            }
            ContextMenuAction::DeleteGlobalChat { conversation_id } => {
                self.select_global_chat_conversation(conversation_id.clone(), cx);
                self.global_chat_state.renaming_id = None;
                self.global_chat_state.confirm_delete_id = Some(conversation_id);
                cx.notify();
            }
            ContextMenuAction::OpenProjectTab { project_id, tab } => {
                self.open_project(project_id, tab, None, cx);
            }
            ContextMenuAction::CopyProjectId { project_id } => {
                cx.write_to_clipboard(ClipboardItem::new_string(project_id));
            }
            ContextMenuAction::OpenTicketDetail(payload) => {
                let crate::context_menu::TicketDetailMenuPayload {
                    ticket_gid,
                    ticket_key,
                    ticket_name,
                    ticket_url,
                    project_id,
                    is_blocked,
                    is_active_run,
                    review_pr,
                } = *payload;
                if is_blocked || is_active_run {
                    self.open_blocked_ticket(project_id, ticket_gid, cx);
                } else {
                    let on_tickets_table = matches!(
                        &self.route,
                        NavRoute::Tickets
                            | NavRoute::Project {
                                tab: ProjectTab::Tickets,
                                ..
                            }
                    );
                    if on_tickets_table {
                        self.navigate_to_ticket_card_view(ticket_gid, ticket_key, cx);
                    } else if let Some(rp) = review_pr {
                        self.open_board_review_modal(
                            ticket_key,
                            ticket_name,
                            rp.pr_number,
                            rp.pr_url,
                            rp.summary,
                            cx,
                        );
                    } else if !ticket_url.trim().is_empty() {
                        cx.open_url(&ticket_url);
                    } else {
                        self.navigate_to_ticket_card_view(ticket_gid, ticket_key, cx);
                    }
                }
            }
            ContextMenuAction::RequestApproveTicket {
                ticket_gid,
                ticket_key,
            } => {
                self.board_state.confirm_action =
                    Some(crate::board_view::BoardConfirmAction::Approve(
                        ticket_gid.clone(),
                    ));
                if matches!(
                    &self.route,
                    NavRoute::Tickets
                        | NavRoute::Project {
                            tab: ProjectTab::Tickets,
                            ..
                        }
                ) {
                    self.navigate_to_ticket_card_view(ticket_gid, ticket_key, cx);
                } else {
                    cx.notify();
                }
            }
            ContextMenuAction::CancelApproveTicket { ticket_gid } => {
                self.approve_board_ticket(&ticket_gid, true, cx);
            }
            ContextMenuAction::SetTicketSkipped { ticket_gid, skip } => {
                self.skip_board_ticket(&ticket_gid, skip, cx);
            }
            ContextMenuAction::PauseTicket { ticket_gid } => {
                self.pause_board_ticket(&ticket_gid, cx);
            }
            ContextMenuAction::ResumeTicket { ticket_gid } => {
                self.resume_board_ticket(&ticket_gid, cx);
            }
            ContextMenuAction::RequestDropTicket {
                ticket_gid,
                ticket_key,
            } => {
                self.board_state.confirm_action = Some(crate::board_view::BoardConfirmAction::Drop(
                    ticket_gid.clone(),
                ));
                if matches!(
                    &self.route,
                    NavRoute::Tickets
                        | NavRoute::Project {
                            tab: ProjectTab::Tickets,
                            ..
                        }
                ) {
                    self.navigate_to_ticket_card_view(ticket_gid, ticket_key, cx);
                } else {
                    cx.notify();
                }
            }
            ContextMenuAction::OpenMilestoneDetail { parent_gid } => {
                self.set_route(
                    DirectNavRoute::Milestones {
                        milestone_gid: Some(parent_gid),
                    },
                    cx,
                );
            }
            ContextMenuAction::RequestMilestoneDone { parent_gid } => {
                self.milestones_state.confirming_done_gid = Some(parent_gid.clone());
                let already_in_detail = matches!(
                    &self.route,
                    NavRoute::Milestones {
                        milestone_gid: Some(cur)
                    } if cur == &parent_gid
                );
                if !already_in_detail {
                    self.set_route(
                        DirectNavRoute::Milestones {
                            milestone_gid: Some(parent_gid),
                        },
                        cx,
                    );
                } else {
                    cx.notify();
                }
            }
            ContextMenuAction::CancelMilestoneDone { parent_gid } => {
                self.submit_milestone_done(&parent_gid, true, false, cx);
            }
            ContextMenuAction::RequestReleaseDeploy(deploy_action) => {
                self.release_state.confirm_action = Some(match deploy_action {
                    ReleaseDeployMenuAction::All { repo, source } => ReleaseConfirmAction::All {
                        repo,
                        source,
                        bump: tp_core::VersionBump::Patch,
                    },
                    ReleaseDeployMenuAction::TicketStaging {
                        ticket_gid, pr_url, ..
                    } => ReleaseConfirmAction::TicketStaging { ticket_gid, pr_url },
                    ReleaseDeployMenuAction::TicketDirect { ticket_gid, pr_url } => {
                        ReleaseConfirmAction::TicketDirect {
                            ticket_gid,
                            pr_url,
                            bump: tp_core::VersionBump::Patch,
                        }
                    }
                    ReleaseDeployMenuAction::TicketPromote { ticket_gid, pr_url } => {
                        ReleaseConfirmAction::TicketPromote {
                            ticket_gid,
                            pr_url,
                            bump: tp_core::VersionBump::Patch,
                        }
                    }
                });
                cx.notify();
            }
            ContextMenuAction::TextInputCut(target) => {
                if let Some((_, focus_handle)) = self.text_input_capabilities_and_focus(&target, cx)
                {
                    window.focus(&focus_handle, cx);
                    focus_handle.dispatch_action(&InputCut, window, cx);
                }
            }
            ContextMenuAction::TextInputCopy(target) => {
                if let Some((_, focus_handle)) = self.text_input_capabilities_and_focus(&target, cx)
                {
                    window.focus(&focus_handle, cx);
                    focus_handle.dispatch_action(&InputCopy, window, cx);
                }
            }
            ContextMenuAction::TextInputPaste(target) => {
                if let Some(paste_target) = composer_image_paste_target(&target)
                    && let Some(item) = cx.read_from_clipboard()
                {
                    let handled = match paste_target {
                        ImageViewerTarget::ProjectChat => {
                            self.handle_chat_clipboard_image_paste(&item, cx)
                        }
                        ImageViewerTarget::GlobalChat => {
                            self.handle_global_chat_clipboard_image_paste(&item, cx)
                        }
                    };
                    if handled {
                        return;
                    }
                }
                if let Some((_, focus_handle)) = self.text_input_capabilities_and_focus(&target, cx)
                {
                    window.focus(&focus_handle, cx);
                    focus_handle.dispatch_action(&InputPaste, window, cx);
                }
            }
            ContextMenuAction::TextInputSelectAll(target) => {
                if let Some((_, focus_handle)) = self.text_input_capabilities_and_focus(&target, cx)
                {
                    window.focus(&focus_handle, cx);
                    focus_handle.dispatch_action(&InputSelectAll, window, cx);
                }
            }
        }
    }

    fn navigate_to_ticket_card_view(
        &mut self,
        ticket_gid: String,
        ticket_key: String,
        cx: &mut Context<Self>,
    ) {
        let ticket = self
            .dashboard_state
            .as_ref()
            .and_then(|d| d.tickets.iter().find(|t| t.gid == ticket_gid));
        let (route, clear_filter) = resolve_ticket_card_navigation(
            ticket,
            ticket_gid,
            ticket_key,
            self.board_state.project_filter.as_deref(),
        );
        if clear_filter {
            self.board_state.project_filter = None;
        }
        self.apply_route(route, true, cx);
    }

    // ------------------------------------------------------------ Automations Actions

    fn load_automations_entry_data(&mut self, cx: &mut Context<Self>) {
        match self.automations_state.sub_view.clone() {
            AutomationsSubView::List => self.fetch_routines_list(cx),
            AutomationsSubView::Runs => {
                if !self.automations_state.routines_loaded {
                    self.fetch_routines_list(cx);
                }
                self.fetch_routine_runs_list(cx);
            }
            AutomationsSubView::Detail { routine_id } => {
                if !self.automations_state.routines_loaded {
                    self.fetch_routines_list(cx);
                }
                self.fetch_routine_detail_data(routine_id, cx);
            }
            AutomationsSubView::RunDetail { run_id, .. } => {
                if !self.automations_state.routines_loaded {
                    self.fetch_routines_list(cx);
                }
                self.fetch_routine_run_detail_data(run_id, cx);
            }
            AutomationsSubView::Builder { .. } => {
                if !self.automations_state.routines_loaded {
                    self.fetch_routines_list(cx);
                }
                if let Some(cid) = self.automations_state.builder_chat_id.clone() {
                    self.fetch_routine_builder_messages_now(cid, cx);
                }
            }
        }
    }

    pub(crate) fn open_automations_list(&mut self, cx: &mut Context<Self>) {
        self.automations_state.sub_view = AutomationsSubView::List;
        self.automations_state.confirm_delete_id = None;
        self.apply_route(NavRoute::Automations, true, cx);
    }

    pub(crate) fn open_automations_runs(&mut self, cx: &mut Context<Self>) {
        self.automations_state.sub_view = AutomationsSubView::Runs;
        self.apply_route(NavRoute::Automations, true, cx);
    }

    pub(crate) fn open_routine_detail(&mut self, routine_id: String, cx: &mut Context<Self>) {
        let same = self
            .automations_state
            .detail_routine
            .as_ref()
            .is_some_and(|r| r.id == routine_id);
        if !same {
            self.automations_state.detail_routine = None;
            self.automations_state.detail_runs.clear();
        }
        self.automations_state.sub_view = AutomationsSubView::Detail { routine_id };
        self.automations_state.confirm_delete_id = None;
        self.automations_state.detail_error = None;
        self.apply_route(NavRoute::Automations, true, cx);
    }

    pub(crate) fn open_routine_run_detail(
        &mut self,
        routine_id: String,
        run_id: i64,
        cx: &mut Context<Self>,
    ) {
        self.automations_state.sub_view = AutomationsSubView::RunDetail {
            routine_id,
            run_id,
        };
        self.automations_state.run_detail = None;
        self.automations_state.run_detail_error = None;
        self.automations_state.run_log_open = false;
        self.apply_route(NavRoute::Automations, true, cx);
    }

    pub(crate) fn open_routine_builder(
        &mut self,
        mode: RoutineBuilderMode,
        routine_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_routine_builder_with_pane(
            mode,
            routine_id,
            RoutineBuilderPaneMode::Chat,
            window,
            cx,
        );
    }

    pub(crate) fn open_routine_builder_with_pane(
        &mut self,
        mode: RoutineBuilderMode,
        routine_id: Option<String>,
        pane: RoutineBuilderPaneMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.automations_state.sub_view = AutomationsSubView::Builder {
            mode,
            routine_id: routine_id.clone(),
        };
        self.automations_state.builder_pane_mode = pane;
        self.automations_state.builder_chat_id = None;
        self.automations_state.builder_chat = None;
        self.automations_state.builder_messages.clear();
        self.automations_state.builder_busy = None;
        self.automations_state.builder_sending = false;
        self.automations_state.builder_stopping = false;
        self.automations_state.builder_error = None;
        self.automations_state.builder_notice = None;
        self.automations_state.builder_saving = false;
        self.automations_state.builder_validation_error = None;
        self.automations_state.builder_save_error = None;
        self.automations_state.last_applied_draft = None;
        self.automations_state.pending_hydrate_draft = None;

        match mode {
            RoutineBuilderMode::Create => {
                self.routine_inputs
                    .reset_empty(&mut self.automations_state.form, window, cx);
            }
            RoutineBuilderMode::Edit => {
                if let Some(rid) = routine_id {
                    if let Some(rt) = self
                        .automations_state
                        .detail_routine
                        .clone()
                        .filter(|r| r.id == rid)
                        .or_else(|| {
                            self.automations_state
                                .routines
                                .iter()
                                .find(|r| r.id == rid)
                                .cloned()
                        })
                    {
                        let draft = RoutineDraft {
                            name: rt.name.clone(),
                            description: rt.description.clone(),
                            schedule_kind: rt.schedule_kind,
                            schedule_spec: rt.schedule_spec.clone(),
                            timezone: rt.timezone.clone(),
                            project_id: rt.project_id.clone(),
                            repo: rt.repo.clone(),
                            notify_mode: rt.notify_mode,
                            timeout_min: rt.timeout_min,
                            prompt: rt.prompt.clone(),
                            enabled: Some(rt.enabled),
                            agent: rt.agent.clone(),
                        };
                        self.automations_state.last_applied_draft = Some(draft.clone());
                        self.routine_inputs.hydrate_from_draft(
                            &draft,
                            &mut self.automations_state.form,
                            window,
                            cx,
                        );
                    } else {
                        self.fetch_routine_detail_data(rid, cx);
                    }
                }
            }
        }

        self.apply_route(NavRoute::Automations, true, cx);
    }

    pub(crate) fn refresh_current_automation_view(&mut self, cx: &mut Context<Self>) {
        match self.automations_state.sub_view.clone() {
            AutomationsSubView::List => self.fetch_routines_list(cx),
            AutomationsSubView::Detail { routine_id } => {
                self.fetch_routine_detail_data(routine_id, cx);
            }
            AutomationsSubView::Runs => self.fetch_routine_runs_list(cx),
            AutomationsSubView::RunDetail { run_id, .. } => {
                self.fetch_routine_run_detail_data(run_id, cx);
            }
            AutomationsSubView::Builder { .. } => {
                if let Some(cid) = self.automations_state.builder_chat_id.clone() {
                    self.fetch_routine_builder_messages_now(cid, cx);
                }
            }
        }
    }

    pub(crate) fn fetch_routines_list(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.automations_state.routines_loading = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_routines(None, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::RoutinesLoaded { profile_id, result });
        });
        cx.notify();
    }

    pub(crate) fn fetch_routine_detail_data(&mut self, routine_id: String, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.automations_state.detail_loading = true;
        let tx = self.event_tx.clone();
        let rid = routine_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_routine_detail(&rid, Some(20))
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::RoutineDetailLoaded {
                profile_id,
                routine_id,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn fetch_routine_runs_list(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.automations_state.runs_loading = true;
        let routine_id = (!self.automations_state.runs_filter_routine_id.is_empty())
            .then(|| self.automations_state.runs_filter_routine_id.clone());
        let status = self
            .automations_state
            .runs_filter_status
            .map(|s| s.as_str().to_string());
        let offset = self.automations_state.runs_offset;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_routine_runs(
                    routine_id.as_deref(),
                    status.as_deref(),
                    Some(ROUTINE_RUNS_PAGE_LIMIT),
                    Some(offset),
                )
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::RoutineRunsLoaded { profile_id, result });
        });
        cx.notify();
    }

    pub(crate) fn fetch_routine_run_detail_data(&mut self, run_id: i64, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.automations_state.run_detail_loading = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_routine_run_detail(run_id, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::RoutineRunDetailLoaded {
                profile_id,
                run_id,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn toggle_routine_enabled(
        &mut self,
        routine_id: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.automations_state.busy_routine_id = Some(routine_id.clone());
        self.automations_state.action_error = None;
        let tx = self.event_tx.clone();
        let rid = routine_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .toggle_routine(&rid, Some(enabled))
                .await
                .map(|r| r.routine)
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::RoutineToggleDone {
                profile_id,
                routine_id,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn trigger_routine_now(&mut self, routine_id: String, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.automations_state.busy_routine_id = Some(routine_id.clone());
        self.automations_state.action_error = None;
        let tx = self.event_tx.clone();
        let rid = routine_id.clone();
        self.runtime.spawn(async move {
            let result = client.run_routine_now(&rid).await.map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::RoutineRunNowDone {
                profile_id,
                routine_id,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn delete_routine_by_id(&mut self, routine_id: String, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.automations_state.busy_routine_id = Some(routine_id.clone());
        self.automations_state.action_error = None;
        let tx = self.event_tx.clone();
        let rid = routine_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .delete_routine(&rid)
                .await
                .map(|r| r.id)
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::RoutineDeleteDone {
                profile_id,
                routine_id,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn stop_active_routine_run(&mut self, run_id: i64, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.automations_state.run_stopping = true;
        self.automations_state.action_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .stop_routine_run(run_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::RoutineRunStopDone {
                profile_id,
                run_id,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn apply_builder_draft_to_form(
        &mut self,
        draft: &RoutineDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.automations_state.last_applied_draft = Some(draft.clone());
        self.routine_inputs
            .hydrate_from_draft(draft, &mut self.automations_state.form, window, cx);
        self.automations_state.builder_notice =
            Some("선택한 초안을 오른쪽 폼에 반영했어요.".to_string());
        cx.notify();
    }

    pub(crate) fn send_routine_builder_message_text(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() || self.automations_state.is_builder_busy() {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.routine_inputs
            .builder_chat
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.automations_state.builder_sending = true;
        self.automations_state.builder_error = None;

        if let Some(chat_id) = self.automations_state.builder_chat_id.clone() {
            self.dispatch_routine_builder_send(chat_id, trimmed, cx);
        } else {
            let routine_id = match &self.automations_state.sub_view {
                AutomationsSubView::Builder {
                    mode: RoutineBuilderMode::Edit,
                    routine_id,
                } => routine_id.clone(),
                _ => None,
            };
            let tx = self.event_tx.clone();
            self.runtime.spawn(async move {
                let result = client
                    .create_routine_builder(routine_id.as_deref())
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(ShellAsyncEvent::RoutineBuilderCreateDone {
                    profile_id,
                    pending_text: Some(trimmed),
                    result,
                });
            });
            cx.notify();
        }
    }

    fn dispatch_routine_builder_send(
        &mut self,
        chat_id: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        let cid = chat_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .send_routine_builder_message(&cid, &text)
                .await
                .map(|r| r.turn)
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::RoutineBuilderSendDone {
                profile_id,
                chat_id,
                result,
            });
        });
        cx.notify();
    }

    fn fetch_routine_builder_messages_now(&mut self, chat_id: String, _cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        let cid = chat_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_routine_builder_messages(&cid)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::RoutineBuilderMessagesLoaded {
                profile_id,
                chat_id,
                poll_seq: None,
                result,
            });
        });
    }

    fn schedule_routine_builder_poll(&mut self, chat_id: String, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let seq = self.automations_state.builder_poll_req.begin();
        let tx = self.event_tx.clone();
        let cid = chat_id.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            let result = client
                .fetch_routine_builder_messages(&cid)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::RoutineBuilderMessagesLoaded {
                profile_id,
                chat_id,
                poll_seq: Some(seq),
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn stop_routine_builder_chat(&mut self, cx: &mut Context<Self>) {
        let Some(chat_id) = self.automations_state.builder_chat_id.clone() else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.automations_state.builder_stopping = true;
        let tx = self.event_tx.clone();
        let cid = chat_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .stop_routine_builder(&cid)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::RoutineBuilderStopDone {
                profile_id,
                chat_id,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn reset_routine_builder_chat(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.automations_state.builder_chat_id = None;
        self.automations_state.builder_chat = None;
        self.automations_state.builder_messages.clear();
        self.automations_state.builder_busy = None;
        self.automations_state.builder_sending = false;
        self.automations_state.builder_error = None;
        self.automations_state.builder_notice = None;
        self.routine_inputs
            .builder_chat
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn submit_routine_builder_save(&mut self, run_now: bool, cx: &mut Context<Self>) {
        let draft = match self
            .routine_inputs
            .build_draft(&self.automations_state.form, cx)
        {
            Ok(d) => d,
            Err(err) => {
                self.automations_state.builder_validation_error = Some(err);
                cx.notify();
                return;
            }
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.automations_state.builder_validation_error = None;
        self.automations_state.builder_save_error = None;
        self.automations_state.builder_saving = true;

        let chat_id = self.automations_state.builder_chat_id.clone();
        let sub_view = self.automations_state.sub_view.clone();
        let tx = self.event_tx.clone();

        self.runtime.spawn(async move {
            let result = if let Some(cid) = chat_id {
                client
                    .apply_routine_builder(&cid, Some(&draft), run_now)
                    .await
                    .map_err(|e| e.to_string())
            } else if let AutomationsSubView::Builder {
                mode: RoutineBuilderMode::Edit,
                routine_id: Some(rid),
            } = sub_view
            {
                let payload = RoutineUpdatePayload {
                    id: rid.clone(),
                    name: Some(draft.name),
                    description: Some(draft.description),
                    enabled: draft.enabled,
                    schedule_kind: Some(draft.schedule_kind),
                    schedule_spec: Some(draft.schedule_spec),
                    timezone: Some(draft.timezone),
                    project_id: Some(draft.project_id),
                    repo: Some(draft.repo),
                    agent: None,
                    timeout_min: Some(draft.timeout_min),
                    notify_mode: Some(draft.notify_mode),
                    prompt: Some(draft.prompt),
                };
                match client.update_routine(&payload).await {
                    Ok(upd) => {
                        if run_now {
                            match client.run_routine_now(&rid).await {
                                Ok(run_res) => Ok(RoutineBuilderApplyResponse {
                                    ok: true,
                                    routine: run_res.routine,
                                    run: Some(run_res.run),
                                }),
                                Err(e) => Err(e.to_string()),
                            }
                        } else {
                            Ok(RoutineBuilderApplyResponse {
                                ok: true,
                                routine: upd.routine,
                                run: None,
                            })
                        }
                    }
                    Err(e) => Err(e.to_string()),
                }
            } else {
                let payload = RoutineCreatePayload {
                    name: draft.name,
                    prompt: draft.prompt,
                    schedule_kind: draft.schedule_kind,
                    schedule_spec: draft.schedule_spec,
                    description: Some(draft.description),
                    enabled: draft.enabled,
                    timezone: Some(draft.timezone),
                    project_id: Some(draft.project_id),
                    repo: Some(draft.repo),
                    agent: None,
                    timeout_min: Some(draft.timeout_min),
                    notify_mode: Some(draft.notify_mode),
                    builder_chat_id: None,
                    run_now: Some(run_now),
                };
                client
                    .create_routine(&payload)
                    .await
                    .map(|r| RoutineBuilderApplyResponse {
                        ok: r.ok,
                        routine: r.routine,
                        run: r.run,
                    })
                    .map_err(|e| e.to_string())
            };

            let _ = tx.send(ShellAsyncEvent::RoutineBuilderSaveDone {
                profile_id,
                run_now,
                result,
            });
        });
        cx.notify();
    }

    // ------------------------------------------------------------ Gardener Actions

    pub(crate) fn open_gardener(&mut self, cx: &mut Context<Self>) {
        self.apply_route(NavRoute::Gardener, true, cx);
    }

    pub(crate) fn refresh_gardener_all(&mut self, cx: &mut Context<Self>) {
        self.refresh_active_profile_meta();
        self.fetch_gardener_overview_data(cx);
        self.fetch_gardener_runs_list(cx);
        if self.gardener_state.tab == GardenerTab::Findings {
            self.fetch_gardener_findings_list(cx);
        }
    }

    pub(crate) fn set_gardener_repo_filter(&mut self, repo: String, cx: &mut Context<Self>) {
        if self.gardener_state.selected_repo != repo {
            apply_gardener_repo_selection(&mut self.gardener_state, repo);
        }
        self.fetch_gardener_runs_list(cx);
        if self.gardener_state.tab == GardenerTab::Findings {
            self.fetch_gardener_findings_list(cx);
        }
        cx.notify();
    }

    pub(crate) fn fetch_gardener_overview_data(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.gardener_state.overview_loading = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_gardener_overview(None, None, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::GardenerOverviewLoaded { profile_id, result });
        });
        cx.notify();
    }

    pub(crate) fn fetch_gardener_runs_list(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.gardener_state.runs_request_seq.begin();
        self.gardener_state.runs_loading = true;
        self.gardener_state.runs_loading_more = false;
        let selected_repo = self.gardener_state.effective_repo().to_string();
        let repo = (!selected_repo.is_empty()).then(|| selected_repo.clone());
        let status_filter = self.gardener_state.runs_status_filter;
        let status = status_filter.map(|s| s.as_str().to_string());
        let limit = self.gardener_state.runs.len().clamp(50, 500) as u32;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_gardener_runs(repo.as_deref(), status.as_deref(), Some(limit), Some(0))
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::GardenerRunsLoaded {
                profile_id,
                repo: selected_repo,
                status: status_filter,
                append: false,
                req_seq,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn fetch_more_gardener_runs(&mut self, cx: &mut Context<Self>) {
        if self.gardener_state.runs_loading || self.gardener_state.runs_loading_more {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let req_seq = self.gardener_state.runs_request_seq.begin();
        self.gardener_state.runs_loading_more = true;
        let selected_repo = self.gardener_state.effective_repo().to_string();
        let repo = (!selected_repo.is_empty()).then(|| selected_repo.clone());
        let status_filter = self.gardener_state.runs_status_filter;
        let status = status_filter.map(|s| s.as_str().to_string());
        let offset = self.gardener_state.runs.len() as u32;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_gardener_runs(repo.as_deref(), status.as_deref(), Some(50), Some(offset))
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::GardenerRunsLoaded {
                profile_id,
                repo: selected_repo,
                status: status_filter,
                append: true,
                req_seq,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn focus_gardener_proposal(&mut self, proposal_id: i64, cx: &mut Context<Self>) {
        let repo_changed = self.gardener_state.focus_proposal(proposal_id);
        if repo_changed {
            self.fetch_gardener_runs_list(cx);
        }
        cx.notify();
    }

    pub(crate) fn open_gardener_run_log(&mut self, run_id: i64, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        if self.gardener_state.selected_run_log_id != Some(run_id) {
            self.gardener_state.run_log = None;
        }
        self.gardener_state.selected_run_log_id = Some(run_id);
        self.gardener_state.run_log_loading = true;
        self.gardener_state.run_log_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_gardener_run_log(run_id, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::GardenerRunLogLoaded {
                profile_id,
                run_id,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn fetch_gardener_findings_list(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.gardener_state.findings_loading = true;
        let selected_repo = self.gardener_state.effective_repo().to_string();
        let repo = (!selected_repo.is_empty()).then(|| selected_repo.clone());
        let status_filter = self.gardener_state.finding_status_filter;
        let status = status_filter.as_query_str();
        let category_filter = self.gardener_state.finding_category_filter.clone();
        let category = (!category_filter.is_empty()).then(|| category_filter.clone());
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_gardener_findings(
                    repo.as_deref(),
                    Some(status),
                    category.as_deref(),
                    Some(200),
                )
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::GardenerFindingsLoaded {
                profile_id,
                repo: selected_repo,
                status: status_filter,
                category: category_filter,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn toggle_gardener_global(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.gardener_state.global_busy = true;
        self.gardener_state.action_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .set_gardener_global_enabled(enabled)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::GardenerGlobalToggleDone {
                profile_id,
                enabled,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn patch_gardener_repo_config(
        &mut self,
        repo: String,
        enabled: Option<bool>,
        mode: Option<GardenMode>,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.gardener_state.busy_repos.insert(repo.clone());
        self.gardener_state.repo_errors.remove(&repo);
        let notice = if let Some(en) = enabled {
            format!("{repo}: 정원사를 {}.", if en { "켰어요" } else { "껐어요" })
        } else if let Some(m) = mode {
            format!("{repo}: 발행 모드를 '{}'로 바꿨어요.", m.label())
        } else {
            format!("{repo}: 설정을 저장했어요.")
        };
        let tx = self.event_tx.clone();
        let r = repo.clone();
        self.runtime.spawn(async move {
            let result = async {
                let cfg = client.fetch_config().await.map_err(|e| e.to_string())?;
                let repo_conf = cfg
                    .get("config")
                    .and_then(|c| c.get("repo"))
                    .and_then(|rm| rm.get(&r))
                    .ok_or_else(|| format!("설정에 없는 레포예요: {r}"))?;
                let value = build_repo_garden_patch(repo_conf, enabled, mode);
                client
                    .post_config(&format!("repo.{r}"), value)
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            }
            .await;
            let _ = tx.send(ShellAsyncEvent::GardenerRepoPatchDone {
                profile_id,
                repo,
                notice,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn trigger_gardener_manual_run(
        &mut self,
        repo: String,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.gardener_state.busy_repos.insert(repo.clone());
        self.gardener_state.repo_errors.remove(&repo);
        let tx = self.event_tx.clone();
        let r = repo.clone();
        self.runtime.spawn(async move {
            let result = client
                .trigger_gardener_run(&r, force)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::GardenerManualRunDone {
                profile_id,
                repo,
                force,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn trigger_gardener_prose_audit_run(
        &mut self,
        repo: String,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.gardener_state.busy_repos.insert(repo.clone());
        self.gardener_state.repo_errors.remove(&repo);
        let tx = self.event_tx.clone();
        let r = repo.clone();
        self.runtime.spawn(async move {
            let result = client
                .trigger_gardener_prose_audit(&r, false)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::GardenerProseAuditDone {
                profile_id,
                repo,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn approve_gardener_proposal_id(
        &mut self,
        proposal_id: i64,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.gardener_state.busy_proposal_id = Some(proposal_id);
        self.gardener_state.proposal_errors.remove(&proposal_id);
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .approve_gardener_proposal(proposal_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::GardenerProposalApproveDone {
                profile_id,
                proposal_id,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn dismiss_gardener_proposal_id(
        &mut self,
        proposal_id: i64,
        reason: String,
        mark_findings_wontfix: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.gardener_state.busy_proposal_id = Some(proposal_id);
        self.gardener_state.proposal_errors.remove(&proposal_id);
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .dismiss_gardener_proposal(proposal_id, &reason, mark_findings_wontfix)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::GardenerProposalDismissDone {
                profile_id,
                proposal_id,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn update_gardener_finding_status(
        &mut self,
        finding_id: i64,
        status: ReviewFindingStatus,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.gardener_state.busy_finding_id = Some(finding_id);
        self.gardener_state.findings_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .update_gardener_findings(&[finding_id], status, None)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::GardenerFindingUpdateDone {
                profile_id,
                finding_id,
                status,
                result,
            });
        });
        cx.notify();
    }

    // ------------------------------------------------------------ Monitoring, Office & Help

    pub(crate) fn open_monitoring(&mut self, section: MonitoringSection, cx: &mut Context<Self>) {
        self.apply_route(NavRoute::Monitoring(section), true, cx);
    }

    pub(crate) fn load_monitoring_section(
        &mut self,
        section: MonitoringSection,
        cx: &mut Context<Self>,
    ) {
        match section {
            MonitoringSection::Hub => {}
            MonitoringSection::Metrics => {
                if self.monitoring_state.metrics_tab == MetricsSubTab::ChatCompactions {
                    self.fetch_chat_compactions_data(cx);
                } else {
                    self.fetch_metrics_data(cx);
                }
            }
            MonitoringSection::ModelEval => {
                let plan = plan_model_eval_entry(&self.route, &self.model_eval_state);
                if plan.fetch_live {
                    self.fetch_model_eval_live(cx);
                }
                if plan.fetch_suites {
                    self.fetch_model_eval_suites(cx);
                }
                if plan.fetch_runs {
                    self.fetch_model_eval_runs(cx);
                }
                if plan.resume_poll {
                    self.sync_model_eval_poll();
                } else {
                    self.model_eval_state.abort_poll();
                }
            }
            MonitoringSection::Reviews => {
                self.fetch_monitoring_reviews(cx);
            }
            MonitoringSection::Dispatch
            | MonitoringSection::Deploy
            | MonitoringSection::Cleanup
            | MonitoringSection::Log => {
                self.fetch_monitoring_log_data(cx);
            }
            MonitoringSection::SystemJobs => {
                self.fetch_system_jobs_data(cx);
            }
            MonitoringSection::SettingsHistory => {
                self.fetch_config_history_data(cx);
            }
        }
    }

    pub(crate) fn open_office(&mut self, cx: &mut Context<Self>) {
        self.apply_route(NavRoute::Office, true, cx);
    }

    pub(crate) fn open_help(&mut self, cx: &mut Context<Self>) {
        self.apply_route(NavRoute::Help, true, cx);
    }

    pub(crate) fn fetch_metrics_data(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.monitoring_state.metrics_loading = true;
        self.monitoring_state.metrics_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_metrics(Some("day"), None, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::MetricsLoaded { profile_id, result });
        });
        cx.notify();
    }

    pub(crate) fn select_comparison_marker(&mut self, marker_id: i64, cx: &mut Context<Self>) {
        self.monitoring_state.selected_marker_id = Some(marker_id);
        let days = self.monitoring_state.comparison_days.clamp(1, 90);
        self.fetch_metrics_comparison(marker_id, days, cx);
    }

    pub(crate) fn fetch_metrics_comparison(
        &mut self,
        marker_id: i64,
        days: i64,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.monitoring_state.comparison_loading = true;
        self.monitoring_state.comparison_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_metrics(None, Some(marker_id), Some(days))
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::MetricsComparisonLoaded {
                profile_id,
                marker_id,
                days,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn submit_metric_marker(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let label = self
            .monitoring_mark_label_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if label.is_empty() {
            self.monitoring_state.mark_error = Some("시점 이름을 입력하세요.".to_string());
            cx.notify();
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.monitoring_state.mark_busy = true;
        self.monitoring_state.mark_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .create_metric_marker(&label)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::MetricMarkerCreated { profile_id, result });
        });
        cx.notify();
    }

    pub(crate) fn fetch_chat_compactions_data(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let period = self.monitoring_state.compaction_period;
        let period_q = period.query_value();
        self.monitoring_state.compactions_loading = true;
        self.monitoring_state.compactions_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_chat_compactions(period_q)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ChatCompactionsLoaded {
                profile_id,
                period,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn fetch_monitoring_reviews(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.monitoring_state.reviews_loading = true;
        self.monitoring_state.reviews_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_reviews()
                .await
                .map(|r| r.reviews)
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::MonitoringReviewsLoaded { profile_id, result });
        });
        cx.notify();
    }

    pub(crate) fn fetch_monitoring_log_data(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.monitoring_state.events_loading = true;
        self.monitoring_state.events_error = None;
        self.monitoring_state.tick_automations_loading = true;
        self.monitoring_state.tick_automations_error = None;

        let tx1 = self.event_tx.clone();
        let pid1 = profile_id.clone();
        let c1 = client.clone();
        self.runtime.spawn(async move {
            let result = c1
                .fetch_events()
                .await
                .map(|r| r.events)
                .map_err(|e| e.to_string());
            let _ = tx1.send(ShellAsyncEvent::MonitoringEventsLoaded {
                profile_id: pid1,
                result,
            });
        });

        let tx2 = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_tick_automations()
                .await
                .map_err(|e| e.to_string());
            let _ = tx2.send(ShellAsyncEvent::TickAutomationsLoaded { profile_id, result });
        });
        cx.notify();
    }

    pub(crate) fn fetch_office_automations(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.monitoring_state.tick_automations_loading = true;
        self.monitoring_state.tick_automations_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_tick_automations()
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::TickAutomationsLoaded { profile_id, result });
        });
        cx.notify();
    }

    pub(crate) fn fetch_system_jobs_data(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.monitoring_state.system_jobs_loading = true;
        self.monitoring_state.system_jobs_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_system_automations()
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::SystemJobsLoaded { profile_id, result });
        });
        cx.notify();
    }

    pub(crate) fn open_system_job_log(
        &mut self,
        job_id: String,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.monitoring_state.selected_job_id = Some(job_id.clone());
        self.monitoring_state.selected_job_log_index = index;
        self.monitoring_state.selected_job_log = None;
        self.monitoring_state.selected_job_log_loading = true;
        self.monitoring_state.selected_job_log_error = None;
        let tx = self.event_tx.clone();
        let jid = job_id.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_system_automation_log(&jid, index)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::SystemJobLogLoaded {
                profile_id,
                job_id,
                index,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn fetch_config_history_data(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.monitoring_state.history_loading = true;
        self.monitoring_state.history_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_config_history(None, None)
                .await
                .map(|r| r.rows)
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ConfigHistoryLoaded { profile_id, result });
        });
        cx.notify();
    }

    // ------------------------------------------------------------ Model Eval

    pub(crate) fn set_model_eval_mode(
        &mut self,
        mode: ModelEvalMode,
        cx: &mut Context<Self>,
    ) {
        if self.model_eval_state.mode == mode {
            return;
        }
        self.model_eval_state.mode = mode;
        self.model_eval_state.hovered_model_key = None;
        self.model_eval_state.run_picker_open = false;
        match mode {
            ModelEvalMode::Live => {
                self.model_eval_state.abort_poll();
                if self.model_eval_state.live_response.is_none()
                    && !self.model_eval_state.live_loading
                {
                    self.fetch_model_eval_live(cx);
                }
            }
            ModelEvalMode::Benchmark => {
                if self.model_eval_state.suites_response.is_none()
                    && !self.model_eval_state.suites_loading
                {
                    self.fetch_model_eval_suites(cx);
                }
                if !self.model_eval_state.runs_loaded && !self.model_eval_state.runs_loading {
                    self.fetch_model_eval_runs(cx);
                } else if let Some(run_id) = self.model_eval_state.active_run_id()
                    && self.model_eval_state.needs_active_run_detail_refresh(run_id)
                {
                    self.fetch_model_eval_run_detail(run_id, cx);
                }
                self.sync_model_eval_poll();
            }
        }
        cx.notify();
    }

    pub(crate) fn set_model_eval_role(
        &mut self,
        role: ModelEvalRole,
        cx: &mut Context<Self>,
    ) {
        if self.model_eval_state.role == role {
            return;
        }
        self.model_eval_state.role = role;
        self.model_eval_state.live_response = None;
        self.model_eval_state.live_error = None;
        self.model_eval_state.live_selected_override = None;
        self.model_eval_state.live_low_sample_expanded = None;
        self.model_eval_state.hovered_model_key = None;
        self.fetch_model_eval_live(cx);
    }

    pub(crate) fn set_model_eval_days(
        &mut self,
        days: ModelEvalDays,
        cx: &mut Context<Self>,
    ) {
        if self.model_eval_state.days == days {
            return;
        }
        self.model_eval_state.days = days;
        self.model_eval_state.live_response = None;
        self.model_eval_state.live_error = None;
        self.model_eval_state.live_selected_override = None;
        self.model_eval_state.live_low_sample_expanded = None;
        self.model_eval_state.hovered_model_key = None;
        self.fetch_model_eval_live(cx);
    }

    pub(crate) fn toggle_live_model_key(&mut self, key: &str) -> bool {
        let mut selected = self.model_eval_state.effective_live_selected();
        let now_selected = tp_core::toggle_selected_model_key(&mut selected, key);
        self.model_eval_state.live_selected_override = Some(selected);
        now_selected
    }

    pub(crate) fn select_all_benchmark_candidates(&mut self, cx: &mut Context<Self>) {
        let catalog = self
            .model_eval_state
            .suites_response
            .as_ref()
            .map(|r| &r.candidates);
        let run_cands = self
            .model_eval_state
            .active_run_summary()
            .map(|r| r.candidates.as_slice())
            .unwrap_or(&[]);
        let opts = build_benchmark_catalog_options(catalog, run_cands);
        self.model_eval_state.selected_candidates = opts.into_iter().map(|o| o.key).collect();
        cx.notify();
    }

    pub(crate) fn select_all_benchmark_suites(&mut self, cx: &mut Context<Self>) {
        if let Some(resp) = self.model_eval_state.suites_response.as_ref() {
            self.model_eval_state.selected_suites =
                resp.suites.iter().map(|s| s.id.clone()).collect();
        }
        cx.notify();
    }

    pub(crate) fn select_all_candidates_in_active_run(&mut self, cx: &mut Context<Self>) {
        if let Some(detail) = self.model_eval_state.active_run_detail.as_ref() {
            self.model_eval_state.selected_candidates = detail
                .run
                .candidates
                .iter()
                .map(|c| c.key.clone())
                .collect();
        }
        cx.notify();
    }

    pub(crate) fn select_model_eval_run(&mut self, run_id: i64, cx: &mut Context<Self>) {
        self.model_eval_state.selected_run_id = Some(run_id);
        self.model_eval_state.expanded_case_id = None;
        self.model_eval_state.hovered_model_key = None;
        if let Some(run) = self.model_eval_state.runs.iter().find(|r| r.id == run_id)
            && !run.candidates.is_empty()
        {
            self.model_eval_state.selected_candidates =
                run.candidates.iter().map(|c| c.key.clone()).collect();
        }
        self.model_eval_state.abort_poll();
        self.fetch_model_eval_run_detail(run_id, cx);
        self.sync_model_eval_poll();
    }

    pub(crate) fn fetch_model_eval_live(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let role = self.model_eval_state.role;
        let days = self.model_eval_state.days;
        let token = self.model_eval_state.live_req.begin();
        self.model_eval_state.live_loading = true;
        self.model_eval_state.live_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .get_model_eval_live(role, days)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ModelEvalLiveLoaded {
                profile_id,
                token,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn fetch_model_eval_suites(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let token = self.model_eval_state.suites_req.begin();
        self.model_eval_state.suites_loading = true;
        self.model_eval_state.suites_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .get_model_eval_suites()
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ModelEvalSuitesLoaded {
                profile_id,
                token,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn fetch_model_eval_runs(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let token = self.model_eval_state.runs_req.begin();
        self.model_eval_state.runs_loading = true;
        self.model_eval_state.runs_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .get_model_eval_runs()
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ModelEvalRunsLoaded {
                profile_id,
                token,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn fetch_model_eval_run_detail(&mut self, run_id: i64, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let token = self.model_eval_state.run_detail_req.begin_with(run_id);
        self.model_eval_state.run_detail_loading = true;
        self.model_eval_state.run_detail_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .get_model_eval_run(run_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ModelEvalRunDetailLoaded {
                profile_id,
                token,
                run_id,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn start_model_eval_benchmark(&mut self, cx: &mut Context<Self>) {
        if self.model_eval_state.starting {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let catalog = self
            .model_eval_state
            .suites_response
            .as_ref()
            .map(|r| &r.candidates);
        let run_cands = self
            .model_eval_state
            .active_run_summary()
            .map(|r| r.candidates.as_slice())
            .unwrap_or(&[]);
        let options = build_benchmark_catalog_options(catalog, run_cands);
        let candidates: Vec<_> = options
            .iter()
            .filter(|o| self.model_eval_state.selected_candidates.contains(&o.key))
            .map(|o| o.to_candidate())
            .collect();
        let suites: Vec<String> = self
            .model_eval_state
            .selected_suites
            .iter()
            .cloned()
            .collect();
        if suites.is_empty() || candidates.is_empty() {
            return;
        }
        if candidates.len() > MAX_BENCHMARK_CANDIDATES {
            self.model_eval_state.action_error = Some(format!(
                "후보 모델은 한 번에 최대 {MAX_BENCHMARK_CANDIDATES}개까지 실행할 수 있어요."
            ));
            cx.notify();
            return;
        }
        let req = ModelEvalStartRequest { suites, candidates };
        let token = self.model_eval_state.start_req.begin();
        self.model_eval_state.starting = true;
        self.model_eval_state.action_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .start_model_eval_run(&req)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ModelEvalStarted {
                profile_id,
                token,
                result,
            });
        });
        cx.notify();
    }

    pub(crate) fn stop_model_eval_benchmark(&mut self, cx: &mut Context<Self>) {
        let Some(run_id) = self.model_eval_state.active_run_id() else {
            return;
        };
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let token = self.model_eval_state.stop_req.begin_with(run_id);
        self.model_eval_state.stopping = true;
        self.model_eval_state.action_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .stop_model_eval_run(run_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::ModelEvalStopped {
                profile_id,
                token,
                run_id,
                result,
            });
        });
        cx.notify();
    }

    fn sync_model_eval_poll(&mut self) {
        let needs_poll = should_poll_model_eval(&self.route, &self.model_eval_state);
        if !needs_poll {
            self.model_eval_state.abort_poll();
            return;
        }
        let target_run_id = self.model_eval_state.active_run_id();
        if self.model_eval_state.poll_abort.is_some()
            && self.model_eval_state.poll_slot.in_flight() == Some(&target_run_id)
        {
            return;
        }
        self.model_eval_state.abort_poll();
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let token = self.model_eval_state.poll_slot.begin_with(target_run_id);
        let tx = self.event_tx.clone();
        let handle = self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
                let runs_result = client
                    .get_model_eval_runs()
                    .await
                    .map_err(|e| e.to_string());
                let detail_result = if let Some(id) = target_run_id {
                    Some(
                        client
                            .get_model_eval_run(id)
                            .await
                            .map_err(|e| e.to_string()),
                    )
                } else {
                    None
                };
                let any_ok = runs_result.is_ok()
                    || detail_result.as_ref().is_some_and(|res| res.is_ok());
                let still_running = !any_ok
                    || runs_result
                        .as_ref()
                        .is_ok_and(|r| r.runs.iter().any(|run| run.status.is_running()))
                    || detail_result
                        .as_ref()
                        .and_then(|res| res.as_ref().ok())
                        .is_some_and(|d| d.run.status.is_running());
                let finished = !still_running;
                if tx
                    .send(ShellAsyncEvent::ModelEvalPolled {
                        profile_id: profile_id.clone(),
                        token,
                        target_run_id,
                        runs_result,
                        detail_result,
                        finished,
                    })
                    .is_err()
                    || finished
                {
                    break;
                }
            }
        });
        self.model_eval_state.poll_abort = Some(handle.abort_handle());
    }

    pub(crate) fn fetch_help_guide_data(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.help_state.loading = true;
        self.help_state.error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .fetch_guide()
                .await
                .map(|r| r.text)
                .map_err(|e| e.to_string());
            let _ = tx.send(ShellAsyncEvent::HelpGuideLoaded { profile_id, result });
        });
        cx.notify();
    }
    fn sync_pending_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(draft) = self.automations_state.pending_hydrate_draft.take() {
            self.routine_inputs
                .hydrate_from_draft(&draft, &mut self.automations_state.form, window, cx);
        }
        if self.monitoring_state.mark_input_sync.take_pending() {
            self.monitoring_mark_label_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        if self.gardener_state.dismiss_input_sync.take_pending() {
            self.gardener_dismiss_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        if self.chat_state.search_input_sync.take_pending() {
            self.chat_search_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        if self.blocked_state.intervention_inputs_sync.take_pending() {
            self.blocked_steer_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.blocked_switch_note_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        if self.image_viewer_text_input_sync.take_pending() {
            self.image_viewer_text_input_sync.begin_sync();
            self.image_viewer_text_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.image_viewer_text_input_sync.end_sync();
        }
        self.sync_pending_settings_inputs(window, cx);
        self.sync_pending_onboard_repo_inputs(window, cx);
        self.sync_pending_chat_composer(window, cx);
        self.sync_pending_chat_memory_input(window, cx);
    }
}

impl Render for DesktopShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_pending_inputs(window, cx);
        if matches!(
            self.route,
            NavRoute::Project {
                tab: ProjectTab::Chat,
                ..
            }
        ) && self
            .chat_state
            .scroll_tracker
            .take_pending_scroll_to_bottom()
        {
            self.chat_state.timeline_scroll_handle.scroll_to_bottom();
        }
        if matches!(self.route, NavRoute::GlobalChat { .. })
            && self
                .global_chat_state
                .scroll_tracker
                .take_pending_scroll_to_bottom()
        {
            self.global_chat_state.timeline_scroll.scroll_to_bottom();
        }

        let theme = TpTheme::global(cx).clone();
        let palette = theme.palette;

        let inputs = self.profile_inputs();
        let switcher_summary = summarize_profile_switcher(
            inputs,
            self.active_profile_id.as_deref(),
            &self.inbox_snapshot.states,
            TP_APP_VERSION,
        );
        let active_profile = self.active_profile();
        let active_report = switcher_summary.active_report.clone();
        let route_hash = self.route.hash();

        let total_inbox_badge: i64 = self
            .inbox_snapshot
            .states
            .values()
            .filter(|s| s.status == ProfileConnectionStatus::Online)
            .map(|s| s.badge.total_badge_count)
            .sum();

        let show_compat_banner = match (&active_profile, &active_report) {
            (Some(p), Some(r)) if r.has_warning => {
                let key = build_compatibility_dismiss_key(&p.id, r);
                key.is_none_or(|k| !self.dismissed_compat_keys.contains(&k))
            }
            _ => false,
        };

        let title_bar = self.render_title_bar(active_profile.as_ref(), &theme, cx);

        let sidebar = (!self.sidebar_collapsed).then(|| {
            self.render_sidebar(
                &switcher_summary,
                active_profile.as_ref(),
                total_inbox_badge,
                switcher_summary.any_urgent,
                &theme,
                cx,
            )
        });

        let main_body: AnyElement = if matches!(self.route, NavRoute::Settings) {
            render_settings_view(self, active_profile.as_ref(), &theme, cx)
        } else if active_profile.is_none() {
            self.render_onboarding(&theme, cx)
        } else {
            match &self.route {
                NavRoute::Inbox => render_inbox_view(self, cx),
                NavRoute::GlobalChat { .. } => render_global_chat_view(
                    self,
                    &self.global_chat_composer_input,
                    &self.global_chat_rename_input,
                    window,
                    cx,
                ),
                NavRoute::Board {
                    ticket_key,
                    ticket_gid,
                    ..
                } => render_board_view(
                    self,
                    active_profile.as_ref(),
                    ticket_key.as_deref(),
                    ticket_gid.as_deref(),
                    &self.board_reply_input,
                    cx,
                ),
                NavRoute::Tickets => render_tickets_view(
                    self,
                    active_profile.as_ref(),
                    None,
                    &self.tickets_search_input,
                    cx,
                ),
                NavRoute::Blocked { .. } => render_blocked_view(
                    self,
                    active_profile.as_ref(),
                    None,
                    &self.blocked_reply_input,
                    &self.blocked_steer_input,
                    &self.blocked_switch_note_input,
                    cx,
                ),
                NavRoute::Milestones { milestone_gid } => render_milestones_view(
                    self,
                    active_profile.as_ref(),
                    milestone_gid.as_deref(),
                    None,
                    &self.board_reply_input,
                    &self.dev_port_input,
                    cx,
                ),
                NavRoute::Release => render_release_view(self, active_profile.as_ref(), cx),
                NavRoute::Office => render_office_view(self, active_profile.as_ref(), cx),
                NavRoute::Automations => {
                    render_automations_view(self, active_profile.as_ref(), cx)
                }
                NavRoute::Gardener => render_gardener_view(self, active_profile.as_ref(), cx),
                NavRoute::Monitoring(sec) => render_monitoring_view(
                    self,
                    active_profile.as_ref(),
                    *sec,
                    &self.monitoring_log_search_input,
                    &self.monitoring_mark_label_input,
                    &self.monitoring_history_scope_search_input,
                    &self.monitoring_history_date_from_input,
                    &self.monitoring_history_date_to_input,
                    cx,
                ),
                NavRoute::Help => render_help_view(self, active_profile.as_ref(), cx),
                NavRoute::Start => {
                    render_start_view(self, active_profile.as_ref(), &theme, cx)
                }
                NavRoute::Update => render_server_update_view(self, &theme, cx),
                NavRoute::Project {
                    project_id, tab, ..
                } => self.render_project_view(
                    active_profile.as_ref(),
                    project_id,
                    *tab,
                    &theme,
                    cx,
                ),
                NavRoute::Settings => {
                    render_settings_view(self, active_profile.as_ref(), &theme, cx)
                }
                NavRoute::WebRoute { label, hash } => {
                    self.render_web_route_view(active_profile.as_ref(), label, hash, &theme)
                }
            }
        };

        let show_app_update_banner = self.update_state.update_available
            && !matches!(self.route, NavRoute::Settings)
            && self.update_state.latest.as_ref().is_some_and(|rel| {
                self.dismissed_update_tag.as_deref() != Some(rel.tag_name.as_str())
            });

        let main_area = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_hidden()
            .bg(palette.background)
            .when(show_app_update_banner, |col| {
                if let Some(rel) = &self.update_state.latest {
                    let cur_label = display_app_version();
                    col.child(
                        div()
                            .flex_shrink_0()
                            .px_5()
                            .pt_3()
                            .child(render_app_update_banner(&cur_label, rel, cx)),
                    )
                } else {
                    col
                }
            })
            .when(show_compat_banner, |col| {
                if let (Some(profile), Some(report)) = (&active_profile, &active_report) {
                    col.child(
                        div()
                            .flex_shrink_0()
                            .px_5()
                            .pt_3()
                            .child(render_compatibility_banner(
                                profile,
                                report,
                                Some(&route_hash),
                                cx,
                            )),
                    )
                } else {
                    col
                }
            })
            .child(main_body);

        let onboard_modal_overlay = self
            .onboard_modal
            .as_ref()
            .filter(|modal| !modal.origin_global_chat)
            .map(|modal| render_onboard_modal(self, modal, window, cx));

        let modal_overlay = self.modal.as_ref().map(|modal| {
            render_profile_modal(
                modal,
                &self.url_input,
                &self.name_input,
                TP_APP_VERSION,
                window,
                cx,
            )
        });

        let compat_modal_overlay = if self.compat_modal_open {
            match (&active_profile, &active_report) {
                (Some(profile), Some(report)) => Some(render_compatibility_modal(
                    profile,
                    report,
                    Some(&route_hash),
                    window,
                    cx,
                )),
                _ => None,
            }
        } else {
            None
        };

        let other_subtasks_modal_overlay =
            self.milestones_state
                .other_subtasks_modal
                .as_ref()
                .map(|modal| {
                    render_other_subtasks_modal(
                        modal,
                        self.milestones_state.done_busy_gid.is_some(),
                        &palette,
                        cx,
                    )
                });

        let board_override_overlay = self.board_state.override_modal.as_ref().map(|modal| {
            render_board_override_modal(
                modal,
                &self.board_override_input,
                self.board_state.busy_ticket_gid.is_some(),
                &palette,
                cx,
            )
        });

        let board_review_overlay = self
            .board_state
            .review_modal
            .as_ref()
            .map(|modal| render_board_review_modal(modal, &palette, cx));

        let chat_image_viewer_overlay = self
            .chat_state
            .image_viewer
            .as_ref()
            .map(|modal| {
                render_image_viewer_modal(
                    modal,
                    ImageViewerTarget::ProjectChat,
                    &self.image_viewer_text_input,
                    self.chat_state.image_attach_disabled_reason(),
                    &palette,
                    window,
                    cx,
                )
            })
            .or_else(|| {
                self.global_chat_state.image_viewer.as_ref().map(|modal| {
                    render_image_viewer_modal(
                        modal,
                        ImageViewerTarget::GlobalChat,
                        &self.image_viewer_text_input,
                        self.global_chat_state.image_attach_disabled_reason(),
                        &palette,
                        window,
                        cx,
                    )
                })
            });

        let chat_memory_overlay = self.chat_state.memory_modal.open.then(|| {
            render_chat_memory_modal(&self.chat_state, &self.chat_memory_input, &palette, cx)
        });

        let chat_search_overlay = self.chat_state.search_modal.open.then(|| {
            render_chat_search_modal(&self.chat_state, &self.chat_fts_search_input, &palette, cx)
        });

        let chat_archive_overlay = self.chat_state.archive_modal_open.then(|| {
            render_chat_archive_modal(
                &self.chat_state,
                &self.chat_search_input,
                &self.chat_rename_input,
                &palette,
                cx,
            )
        });

        let global_chat_archive_overlay = self.global_chat_state.archive_modal_open.then(|| {
            render_global_chat_archive_modal(
                &self.global_chat_state,
                &self.global_chat_archive_search_input,
                &palette,
                cx,
            )
        });

        let palette_overlay = self
            .palette_state
            .open
            .then(|| render_command_palette(self, &self.palette_input, window, cx));

        if let Some(open) = self.context_menu.open.as_ref()
            && open.opened_viewport != window.viewport_size()
        {
            self.context_menu.close();
        }
        let context_menu_overlay = self
            .context_menu
            .open
            .as_ref()
            .map(|menu| render_context_menu_overlay(menu, window, cx));

        let rem_size = window.rem_size();

        if self.needs_root_focus {
            self.needs_root_focus = false;
            if !self.palette_state.open && self.onboard_modal.is_none() && self.modal.is_none() {
                window.focus(&self.focus_handle, cx);
            }
        } else if window.focused(cx).is_none() {
            window.focus(&self.focus_handle, cx);
        }

        div()
            .id("desktop-shell-root")
            .key_context(DESKTOP_SHELL_KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !this.focus_handle.contains_focused(window, cx) {
                        window.focus(&this.focus_handle, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, window, cx| {
                    this.on_navigate_back(&NavigateBack, window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, window, cx| {
                    this.on_navigate_forward(&NavigateForward, window, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                if this.context_menu.is_open() && ev.keystroke.key.as_str() == "escape" {
                    this.close_context_menu(cx);
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this
                    .onboard_modal
                    .as_ref()
                    .is_none_or(|m| m.origin_global_chat)
                    && this.modal.is_none()
                    && !this.palette_state.open
                    && !this.more_menu_open
                    && !this.switcher_open
                    && !this.chat_state.memory_modal.open
                    && !this.chat_state.search_modal.open
                    && !this.chat_state.archive_modal_open
                    && !this.global_chat_state.archive_modal_open
                    && let Some((target, modal)) = this
                        .chat_state
                        .image_viewer
                        .as_ref()
                        .map(|m| (ImageViewerTarget::ProjectChat, m))
                        .or_else(|| {
                            this.global_chat_state
                                .image_viewer
                                .as_ref()
                                .map(|m| (ImageViewerTarget::GlobalChat, m))
                        })
                    && let Some(action) = resolve_image_viewer_key_action(
                        ev.keystroke.key.as_str(),
                        ev.keystroke.modifiers.control,
                        ev.keystroke.modifiers.alt,
                        ev.keystroke.modifiers.shift,
                        ev.keystroke.modifiers.platform,
                        cfg!(target_os = "macos"),
                        modal.items.len(),
                        modal.text_draft.is_some(),
                    )
                {
                    this.handle_image_viewer_key_action(target, action, window, cx);
                    cx.stop_propagation();
                    return;
                }
                if ev.keystroke.key.as_str() == "escape" {
                    if this
                        .onboard_modal
                        .as_ref()
                        .is_some_and(|m| !m.origin_global_chat)
                    {
                        this.close_onboard_modal(window, cx);
                        cx.stop_propagation();
                    } else if this.global_chat_state.draft_panel_open
                        && !this.more_menu_open
                        && !this.switcher_open
                        && this.chat_state.image_viewer.is_none()
                        && this.global_chat_state.image_viewer.is_none()
                    {
                        this.global_chat_state.draft_panel_open = false;
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                        cx.stop_propagation();
                    } else if this.more_menu_open {
                        this.close_more_menu(cx);
                        cx.stop_propagation();
                    } else if this.switcher_open {
                        this.close_switcher(cx);
                        cx.stop_propagation();
                    } else if let Some(modal) = this.chat_state.image_viewer.as_ref() {
                        if modal.text_draft.is_some() {
                            this.cancel_image_viewer_text_draft(
                                ImageViewerTarget::ProjectChat,
                                window,
                                cx,
                            );
                        } else {
                            this.request_close_image_viewer(
                                ImageViewerTarget::ProjectChat,
                                window,
                                cx,
                            );
                        }
                        cx.stop_propagation();
                    } else if let Some(modal) = this.global_chat_state.image_viewer.as_ref() {
                        if modal.text_draft.is_some() {
                            this.cancel_image_viewer_text_draft(
                                ImageViewerTarget::GlobalChat,
                                window,
                                cx,
                            );
                        } else {
                            this.request_close_image_viewer(
                                ImageViewerTarget::GlobalChat,
                                window,
                                cx,
                            );
                        }
                        cx.stop_propagation();
                    } else if this.chat_state.memory_modal.open {
                        this.close_chat_memory_modal(cx);
                        cx.stop_propagation();
                    } else if this.chat_state.search_modal.open {
                        this.close_chat_search_modal(cx);
                        cx.stop_propagation();
                    } else if this.chat_state.archive_modal_open {
                        this.close_chat_archive_modal(cx);
                        cx.stop_propagation();
                    } else if this.global_chat_state.archive_modal_open {
                        this.global_chat_state.archive_modal_open = false;
                        cx.notify();
                        cx.stop_propagation();
                    } else if this.chat_state.btw.open {
                        this.close_btw_panel(window, cx);
                        cx.stop_propagation();
                    }
                }
            }))
            .on_action(cx.listener(Self::on_zoom_in))
            .on_action(cx.listener(Self::on_zoom_out))
            .on_action(cx.listener(Self::on_zoom_reset))
            .on_action(cx.listener(Self::on_open_command_palette))
            .on_action(cx.listener(Self::on_paste_chat_clipboard))
            .on_action(cx.listener(Self::on_navigate_back))
            .on_action(cx.listener(Self::on_navigate_forward))
            .on_action(cx.listener(Self::on_switch_profile_1))
            .on_action(cx.listener(Self::on_switch_profile_2))
            .on_action(cx.listener(Self::on_switch_profile_3))
            .on_action(cx.listener(Self::on_switch_profile_4))
            .on_action(cx.listener(Self::on_switch_profile_5))
            .on_action(cx.listener(Self::on_switch_profile_6))
            .on_action(cx.listener(Self::on_switch_profile_7))
            .on_action(cx.listener(Self::on_switch_profile_8))
            .on_action(cx.listener(Self::on_switch_profile_9))
            .relative()
            .size_full()
            .bg(palette.background)
            .text_color(palette.text_main)
            .font_family(theme.typography.sans_family.clone())
            .child(
                v_flex()
                    .size_full()
                    .child(title_bar)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(
                                h_flex()
                                    .items_stretch()
                                    .size_full()
                                    .min_h_0()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .when_some(sidebar, |row, sb| row.child(sb))
                                    .child(main_area),
                            )
                            .when(self.switcher_open && !self.sidebar_collapsed, |body| {
                                body.child(render_switcher_dropdown(
                                    &switcher_summary,
                                    rem_size,
                                    cx,
                                ))
                            })
                            .when(self.more_menu_open && !self.sidebar_collapsed, |body| {
                                body.child(self.render_sidebar_more_menu(&theme, rem_size, cx))
                            })
                            .when_some(compat_modal_overlay, |body, ov| body.child(ov))
                            .when_some(other_subtasks_modal_overlay, |body, ov| body.child(ov))
                            .when_some(board_override_overlay, |body, ov| body.child(ov))
                            .when_some(board_review_overlay, |body, ov| body.child(ov))
                            .when_some(chat_image_viewer_overlay, |body, ov| body.child(ov))
                            .when_some(onboard_modal_overlay, |body, ov| body.child(ov))
                            .when_some(chat_memory_overlay, |body, ov| body.child(ov))
                            .when_some(chat_search_overlay, |body, ov| body.child(ov))
                            .when_some(chat_archive_overlay, |body, ov| body.child(ov))
                            .when_some(global_chat_archive_overlay, |body, ov| body.child(ov))
                            .when_some(modal_overlay, |body, ov| body.child(ov))
                            .when_some(palette_overlay, |body, ov| body.child(ov)),
                    ),
            )
            .when_some(context_menu_overlay, |root, ov| root.child(ov))
    }
}

impl DesktopShell {
    fn render_title_bar(
        &self,
        active_profile: Option<&ServerProfile>,
        theme: &TpTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = theme.palette;
        let is_macos = cfg!(target_os = "macos");
        let route_label = self.route.titlebar_label(&self.chat_state.projects);
        let sidebar_icon = if self.sidebar_collapsed {
            IconName::PanelLeftOpen
        } else {
            IconName::PanelLeftClose
        };
        let sidebar_tooltip = if self.sidebar_collapsed {
            "사이드바 펼치기"
        } else {
            "사이드바 접기"
        };
        let can_back = self.can_navigate_back();
        let can_forward = self.can_navigate_forward();
        let back_tooltip = if is_macos {
            "뒤로가기 (⌘[)"
        } else {
            "뒤로가기 (Alt+←)"
        };
        let forward_tooltip = if is_macos {
            "앞으로가기 (⌘])"
        } else {
            "앞으로가기 (Alt+→)"
        };

        let left = h_flex()
            .items_center()
            .gap_1p5()
            .flex_shrink_0()
            .when(!is_macos, |row| {
                row.child(
                    div()
                        .size(px(18.))
                        .flex_shrink_0()
                        .rounded(px(5.))
                        .bg(palette.primary)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.))
                        .font_bold()
                        .text_color(palette.white)
                        .child("tp"),
                )
            })
            .child(
                Button::new("titlebar-sidebar-toggle")
                    .occlude()
                    .ghost()
                    .small()
                    .icon(sidebar_icon)
                    .tooltip(sidebar_tooltip)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_sidebar(cx);
                    })),
            )
            .child(
                Button::new("titlebar-nav-back")
                    .occlude()
                    .ghost()
                    .small()
                    .icon(IconName::ArrowLeft)
                    .disabled(!can_back)
                    .tooltip(back_tooltip)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.can_navigate_back()
                            && this.guard_unsaved_image_viewer_navigation(window, cx)
                        {
                            return;
                        }
                        this.navigate_back(cx);
                    })),
            )
            .child(
                Button::new("titlebar-nav-forward")
                    .occlude()
                    .ghost()
                    .small()
                    .icon(IconName::ArrowRight)
                    .disabled(!can_forward)
                    .tooltip(forward_tooltip)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.can_navigate_forward()
                            && this.guard_unsaved_image_viewer_navigation(window, cx)
                        {
                            return;
                        }
                        this.navigate_forward(cx);
                    })),
            );

        let center = if let Some(profile) = active_profile {
            let tokens = profile_color_tokens(&palette, profile.color);
            h_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .justify_center()
                .px_3()
                .gap_1p5()
                .child(
                    div()
                        .size(px(7.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(tokens.dot),
                )
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .truncate()
                        .child(profile.display_name().to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .flex_shrink_0()
                        .text_color(palette.text_muted)
                        .child("·"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .truncate()
                        .child(route_label),
                )
        } else {
            h_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .justify_center()
                .px_3()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("toothpaste"),
                )
                .when(matches!(self.route, NavRoute::Settings), |row| {
                    row.child(
                        div()
                            .text_xs()
                            .flex_shrink_0()
                            .text_color(palette.text_muted)
                            .child("·"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .child(route_label),
                    )
                })
        };

        TitleBar::new()
            .h(TITLE_BAR_HEIGHT)
            .bg(palette.surface)
            .border_color(palette.border)
            .text_color(palette.text_main)
            .child(left)
            .child(center)
            .when(is_macos, |bar| bar.child(div().w(px(164.)).flex_shrink_0()))
            .into_any_element()
    }

    fn render_sidebar(
        &self,
        switcher_summary: &tp_core::ProfileSwitcherSummary,
        active_profile: Option<&ServerProfile>,
        total_inbox_badge: i64,
        any_urgent: bool,
        theme: &TpTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = theme.palette;

        let connection_indicator = match &self.active_status_error {
            Some((ProfileConnectionStatus::Unauthorized, msg)) => ActiveConnectionIndicator {
                tone: ConnectionDotTone::Disconnected,
                tooltip: if msg.trim().is_empty() {
                    "인증 오류".to_string()
                } else {
                    msg.clone()
                },
            },
            Some((ProfileConnectionStatus::Offline, _)) => ActiveConnectionIndicator {
                tone: ConnectionDotTone::Disconnected,
                tooltip: "연결 끊김 · 오프라인".to_string(),
            },
            _ if active_profile.is_none() => ActiveConnectionIndicator {
                tone: ConnectionDotTone::Disconnected,
                tooltip: "미연결".to_string(),
            },
            _ if self.active_stream_connected => ActiveConnectionIndicator {
                tone: ConnectionDotTone::Connected,
                tooltip: "실시간 SSE 연결됨".to_string(),
            },
            _ if self.dashboard_state.is_none() => ActiveConnectionIndicator {
                tone: ConnectionDotTone::Reconnecting,
                tooltip: "재연결 중…".to_string(),
            },
            _ => ActiveConnectionIndicator {
                tone: ConnectionDotTone::Reconnecting,
                tooltip: "재연결 중 · 폴링 대체".to_string(),
            },
        };

        let starred_ids: Vec<String> = active_profile
            .map(|p| self.store.starred_projects(&p.id))
            .unwrap_or_default();
        let starred_set: HashSet<&str> = starred_ids.iter().map(String::as_str).collect();
        let sorted_projects = sort_projects_with_stars(&self.chat_state.projects, &starred_ids);

        let mut projects_section = v_flex().gap_1();
        if active_profile.is_some() {
            projects_section = projects_section.child(
                h_flex()
                    .pt_3()
                    .pb_1()
                    .px_3()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .font_semibold()
                            .text_color(palette.text_muted)
                            .child("프로젝트"),
                    )
                    .child(
                        div()
                            .id("sidebar-projects-add")
                            .cursor_pointer()
                            .rounded_md()
                            .p_1()
                            .text_color(palette.text_muted)
                            .hover(|s| s.bg(palette.grey.s100).text_color(palette.text_main))
                            .tooltip(|window, cx| Tooltip::new("프로젝트 추가").build(window, cx))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_onboard_modal(window, cx);
                            }))
                            .child(Icon::new(IconName::Plus).size(rems(0.85))),
                    ),
            );

            if self.chat_state.projects_loading && sorted_projects.is_empty() {
                projects_section = projects_section.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child("프로젝트 불러오는 중…"),
                );
            } else if let Some(err) = self
                .chat_state
                .projects_error
                .as_ref()
                .filter(|_| sorted_projects.is_empty())
            {
                projects_section = projects_section.child(
                    v_flex()
                        .px_3()
                        .py_1p5()
                        .gap_1()
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.danger.s700)
                                .truncate()
                                .child(err.clone()),
                        ),
                );
            } else if sorted_projects.is_empty() {
                projects_section = projects_section.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child("등록된 프로젝트가 없어요."),
                );
            } else {
                for (idx, proj) in sorted_projects.iter().enumerate() {
                    let pid = proj.id.clone();
                    let pid_ctx = proj.id.clone();
                    let pid_star = proj.id.clone();
                    let active = matches!(
                        &self.route,
                        NavRoute::Project { project_id, .. } if project_id == &proj.id
                    );
                    let is_starred = starred_set.contains(proj.id.as_str());
                    let is_running = proj.running > 0;
                    let unread = proj.unread;

                    projects_section = projects_section.child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_1()
                            .rounded_lg()
                            .px_2()
                            .py_1()
                            .bg(if active {
                                palette.primary_scale.s50
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| if active { s } else { s.bg(palette.grey.s50) })
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    this.open_context_menu(
                                        ev.position,
                                        build_sidebar_project_menu_items(&pid_ctx),
                                        window,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                }),
                            )
                            .child(
                                h_flex()
                                    .id(("sidebar-project", idx))
                                    .cursor_pointer()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2()
                                    .px_1()
                                    .py_0p5()
                                    .text_color(if active {
                                        palette.primary
                                    } else {
                                        palette.text_main
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let target_tab = match &this.route {
                                            NavRoute::Project {
                                                project_id, tab, ..
                                            } if project_id == &pid => *tab,
                                            _ => ProjectTab::Chat,
                                        };
                                        this.open_project(pid.clone(), target_tab, None, cx);
                                    }))
                                    .child(
                                        div()
                                            .relative()
                                            .flex_shrink_0()
                                            .child(Icon::new(IconName::Folder).size(rems(1.05)))
                                            .when(is_running, |icon_box| {
                                                icon_box.child(
                                                    div()
                                                        .absolute()
                                                        .top(rems(-0.15))
                                                        .right(rems(-0.15))
                                                        .size(rems(0.48))
                                                        .rounded_full()
                                                        .bg(palette.primary)
                                                        .border_1()
                                                        .border_color(palette.surface),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_sm()
                                            .font_medium()
                                            .child(proj.name.clone()),
                                    )
                                    .when(unread > 0, |row| {
                                        row.child(pill_badge(
                                            unread.to_string(),
                                            PillTone::Primary,
                                            &palette,
                                            None,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .id(("sidebar-project-star", idx))
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .rounded_md()
                                    .p_1()
                                    .text_color(if is_starred {
                                        palette.warning.s500
                                    } else {
                                        palette.text_muted
                                    })
                                    .hover(|s| {
                                        s.bg(palette.grey.s100).text_color(if is_starred {
                                            palette.warning.s500
                                        } else {
                                            palette.text_main
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_project_star(&pid_star, cx);
                                    }))
                                    .child(
                                        Icon::new(if is_starred {
                                            IconName::StarFill
                                        } else {
                                            IconName::Star
                                        })
                                        .size(rems(0.92)),
                                    ),
                            ),
                    );
                }
            }
        }

        let server_update_version = self
            .dashboard_state
            .as_ref()
            .and_then(|s| s.meta.version.update.clone())
            .filter(|v| !v.trim().is_empty());
        let more_indicator = SidebarMoreIndicator {
            active: self.route.is_more_menu_route(),
            open: self.more_menu_open,
            gardener_pending: self.gardener_state.pending_proposals_count(),
            server_update_version,
            active_label: self.route.more_menu_active_label().map(str::to_string),
        };

        v_flex()
            .w(rems(17.0))
            .flex_shrink_0()
            .h_full()
            .bg(palette.surface)
            .border_r_1()
            .border_color(palette.border)
            .child(render_switcher_trigger(
                switcher_summary,
                self.switcher_open,
                Some(&connection_indicator),
                cx,
            ))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_3()
                    .gap_1()
                    .child(
                        h_flex()
                            .id("sidebar-cmd-palette-trigger")
                            .cursor_pointer()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.background)
                            .px_2p5()
                            .py_1p5()
                            .mb_1()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .hover(|s| s.border_color(palette.primary).text_color(palette.text_main))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_command_palette(window, cx);
                            }))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(Icon::new(IconName::Search).size(rems(0.85)))
                                    .child("빠른 이동…"),
                            )
                            .child(
                                div()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(palette.border)
                                    .px_1()
                                    .text_size(rems(0.68))
                                    .child(if cfg!(target_os = "macos") {
                                        "⌘K"
                                    } else {
                                        "Ctrl+K"
                                    }),
                            ),
                    )
                    .child(sidebar_nav_item(
                        "nav-inbox",
                        IconName::Inbox,
                        "수신함",
                        matches!(self.route, NavRoute::Inbox),
                        (total_inbox_badge > 0).then(|| {
                            pill_badge(
                                total_inbox_badge.to_string(),
                                if any_urgent {
                                    PillTone::Danger
                                } else {
                                    PillTone::Primary
                                },
                                &palette,
                                None,
                            )
                        }),
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.set_route(DirectNavRoute::Inbox, cx);
                        }),
                    ))
                    .child(sidebar_nav_item(
                        "nav-global-chat",
                        IconName::SquareTerminal,
                        "전체 대화",
                        matches!(self.route, NavRoute::GlobalChat { .. }),
                        None,
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.set_route(
                                DirectNavRoute::GlobalChat {
                                    conversation_id: None,
                                },
                                cx,
                            );
                        }),
                    ))
                    .child(sidebar_nav_item(
                        "nav-board",
                        IconName::LayoutDashboard,
                        "보드",
                        matches!(self.route, NavRoute::Board { .. }),
                        None,
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.set_route(
                                DirectNavRoute::Board {
                                    ticket_key: None,
                                    ticket_gid: None,
                                    project_id: None,
                                },
                                cx,
                            );
                        }),
                    ))
                    .child(sidebar_nav_item(
                        "nav-release",
                        IconName::ArrowUp,
                        "배포",
                        matches!(self.route, NavRoute::Release),
                        None,
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.set_route(DirectNavRoute::Release, cx);
                        }),
                    ))
                    .child(sidebar_nav_item(
                        "nav-automations",
                        IconName::Bot,
                        "자동화",
                        matches!(self.route, NavRoute::Automations),
                        (self.automations_state.stats.running > 0).then(|| {
                            pill_badge(
                                self.automations_state.stats.running.to_string(),
                                PillTone::Info,
                                &palette,
                                None,
                            )
                        }),
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.open_automations_list(cx);
                        }),
                    ))
                    .child(sidebar_nav_item(
                        "nav-model-eval",
                        IconName::ChartPie,
                        "모델 평가",
                        matches!(self.route, NavRoute::Monitoring(MonitoringSection::ModelEval)),
                        None,
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.open_monitoring(MonitoringSection::ModelEval, cx);
                        }),
                    ))
                    .child(render_sidebar_more_trigger(&more_indicator, theme, cx))
                    .child(projects_section),
            )
            .when_some(
                render_usage_card_section(
                    &self.usage_state,
                    self.active_profile_id.as_deref(),
                    &palette,
                ),
                |col, card| col.child(card),
            )
            .child(render_sidebar_footer(
                switcher_summary,
                matches!(self.route, NavRoute::Settings),
                self.update_state.update_available,
                cx,
            ))
            .into_any_element()
    }

    fn render_sidebar_more_menu(
        &self,
        theme: &TpTheme,
        rem_size: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = theme.palette;
        let pending = self.gardener_state.pending_proposals_count();
        let show_start = (!self.chat_state.projects_loading && self.chat_state.projects.is_empty())
            || matches!(self.route, NavRoute::Start);
        let server_update_ver = self
            .dashboard_state
            .as_ref()
            .and_then(|s| s.meta.version.update.clone())
            .filter(|v| !v.trim().is_empty());
        let show_update =
            server_update_ver.is_some() || matches!(self.route, NavRoute::Update);

        div()
            .id("sidebar-more-menu-backdrop")
            .absolute()
            .inset_0()
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_more_menu(cx);
            }))
            .child(
                v_flex()
                    .id("sidebar-more-menu")
                    .absolute()
                    .top(more_menu_top_offset(rem_size))
                    .left(rems(0.75))
                    .w(rems(15.5))
                    .rounded_xl()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .shadow_lg()
                    .p_2()
                    .gap_1()
                    .on_click(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .px_2p5()
                            .py_1()
                            .text_size(text_secondary_size())
                            .font_semibold()
                            .text_color(palette.text_muted)
                            .child("더보기"),
                    )
                    .child(sidebar_nav_item(
                        "nav-milestones",
                        IconName::Network,
                        "마일스톤",
                        matches!(self.route, NavRoute::Milestones { .. }),
                        None,
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.set_route(
                                DirectNavRoute::Milestones {
                                    milestone_gid: None,
                                },
                                cx,
                            );
                        }),
                    ))
                    .child(sidebar_nav_item(
                        "nav-gardener",
                        IconName::CircleCheck,
                        "정원사",
                        matches!(self.route, NavRoute::Gardener),
                        (pending > 0).then(|| {
                            pill_badge(
                                format!("· {pending}"),
                                PillTone::Warning,
                                &palette,
                                None,
                            )
                        }),
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.open_gardener(cx);
                        }),
                    ))
                    .child(sidebar_nav_item(
                        "nav-office",
                        IconName::LayoutDashboard,
                        "작업실",
                        matches!(self.route, NavRoute::Office),
                        None,
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.open_office(cx);
                        }),
                    ))
                    .child(sidebar_nav_item(
                        "nav-monitoring",
                        IconName::Info,
                        "모니터링",
                        matches!(
                            self.route,
                            NavRoute::Monitoring(section) if section != MonitoringSection::ModelEval
                        ),
                        None,
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.open_monitoring(MonitoringSection::Hub, cx);
                        }),
                    ))
                    .child(sidebar_nav_item(
                        "nav-help",
                        IconName::Info,
                        "도움말",
                        matches!(self.route, NavRoute::Help),
                        None,
                        theme,
                        cx.listener(|this, _, _, cx| {
                            this.open_help(cx);
                        }),
                    ))
                    .when(show_start, |col| {
                        col.child(sidebar_nav_item(
                            "nav-start",
                            IconName::Star,
                            "시작하기",
                            matches!(self.route, NavRoute::Start),
                            None,
                            theme,
                            cx.listener(|this, _, _, cx| {
                                this.open_start(cx);
                            }),
                        ))
                    })
                    .when(show_update, |col| {
                        let label = match &server_update_ver {
                            Some(v) => format!("업데이트 {v}"),
                            None => "업데이트".to_string(),
                        };
                        col.child(sidebar_nav_item(
                            "nav-server-update",
                            IconName::ArrowUp,
                            &label,
                            matches!(self.route, NavRoute::Update),
                            server_update_ver
                                .clone()
                                .map(|_| pill_badge("새 버전", PillTone::Info, &palette, None)),
                            theme,
                            cx.listener(|this, _, _, cx| {
                                this.open_server_update(cx);
                            }),
                        ))
                    }),
            )
            .into_any_element()
    }

    fn render_project_view(
        &self,
        profile: Option<&ServerProfile>,
        project_id: &str,
        tab: ProjectTab,
        theme: &TpTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = theme.palette;
        let project = self
            .chat_state
            .projects
            .iter()
            .find(|p| p.id == project_id);
        let project_name = project
            .map(|p| p.name.clone())
            .unwrap_or_else(|| project_id.to_string());
        let is_starred = profile
            .map(|p| self.store.is_project_starred(&p.id, project_id))
            .unwrap_or(false);
        let is_running = project.is_some_and(|p| p.running > 0);
        let repo_summary: Option<String> = project
            .filter(|p| !p.repos.is_empty())
            .map(|p| {
                p.repos
                    .iter()
                    .map(|r| r.name.as_str())
                    .collect::<Vec<_>>()
                    .join(" · ")
            });

        let pid_star = project_id.to_string();
        let pid_chat = project_id.to_string();
        let pid_board = project_id.to_string();
        let pid_tickets = project_id.to_string();
        let pid_blocked = project_id.to_string();
        let pid_milestones = project_id.to_string();

        let header = v_flex()
            .w_full()
            .flex_shrink_0()
            .border_b_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .px_6()
            .pt_3p5()
            .gap_2p5()
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .min_w_0()
                            .child(
                                div()
                                    .text_xl()
                                    .font_bold()
                                    .text_color(palette.text_main)
                                    .truncate()
                                    .child(project_name),
                            )
                            .child(
                                div()
                                    .id("project-header-star")
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .rounded_md()
                                    .p_1()
                                    .text_color(if is_starred {
                                        palette.warning.s500
                                    } else {
                                        palette.text_muted
                                    })
                                    .hover(|s| {
                                        s.bg(palette.grey.s100).text_color(if is_starred {
                                            palette.warning.s500
                                        } else {
                                            palette.text_main
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_project_star(&pid_star, cx);
                                    }))
                                    .child(
                                        Icon::new(if is_starred {
                                            IconName::StarFill
                                        } else {
                                            IconName::Star
                                        })
                                        .size(rems(1.1)),
                                    ),
                            )
                            .when_some(profile, |row, p| {
                                row.child(server_color_badge(p.display_name(), p.color, &palette))
                            })
                            .when(is_running, |row| {
                                row.child(pill_badge("답 쓰는 중", PillTone::Info, &palette, None))
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(
                                Button::new("project-refresh")
                                    .secondary()
                                    .icon(IconName::RefreshCw)
                                    .loading(
                                        matches!(
                                            tab,
                                            ProjectTab::Board
                                                | ProjectTab::Tickets
                                                | ProjectTab::Blocked
                                                | ProjectTab::Milestones
                                        ) && self.board_state.refreshing,
                                    )
                                    .disabled(
                                        matches!(
                                            tab,
                                            ProjectTab::Board
                                                | ProjectTab::Tickets
                                                | ProjectTab::Blocked
                                                | ProjectTab::Milestones
                                        ) && self.board_state.refreshing,
                                    )
                                    .label("새로고침")
                                    .on_click(cx.listener(move |this, _, _, cx| match tab {
                                        ProjectTab::Chat => this.refresh_chat_view(cx),
                                        ProjectTab::Blocked => {
                                            this.refresh_sidebar_projects(cx);
                                            this.refresh_board_state(cx);
                                            this.reload_selected_blocked_history(cx);
                                        }
                                        ProjectTab::Board
                                        | ProjectTab::Tickets
                                        | ProjectTab::Milestones => {
                                            this.refresh_sidebar_projects(cx);
                                            this.refresh_board_state(cx);
                                        }
                                        ProjectTab::Settings => {
                                            this.load_global_config(cx);
                                            this.refresh_sidebar_projects(cx);
                                        }
                                    })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_4()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(project_tab_item(
                                "project-tab-chat",
                                IconName::Bot,
                                "채팅",
                                tab == ProjectTab::Chat,
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    this.open_project(pid_chat.clone(), ProjectTab::Chat, None, cx);
                                }),
                            ))
                            .child(project_tab_item(
                                "project-tab-board",
                                IconName::LayoutDashboard,
                                "보드",
                                tab == ProjectTab::Board,
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    this.open_project(
                                        pid_board.clone(),
                                        ProjectTab::Board,
                                        None,
                                        cx,
                                    );
                                }),
                            ))
                            .child(project_tab_item(
                                "project-tab-tickets",
                                IconName::Info,
                                "전체 티켓",
                                tab == ProjectTab::Tickets,
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    this.open_project(
                                        pid_tickets.clone(),
                                        ProjectTab::Tickets,
                                        None,
                                        cx,
                                    );
                                }),
                            ))
                            .child(project_tab_item(
                                "project-tab-blocked",
                                IconName::TriangleAlert,
                                "막힘",
                                tab == ProjectTab::Blocked,
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    this.open_project(
                                        pid_blocked.clone(),
                                        ProjectTab::Blocked,
                                        None,
                                        cx,
                                    );
                                }),
                            ))
                            .child(project_tab_item(
                                "project-tab-milestones",
                                IconName::Network,
                                "마일스톤",
                                tab == ProjectTab::Milestones,
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    this.open_project(
                                        pid_milestones.clone(),
                                        ProjectTab::Milestones,
                                        None,
                                        cx,
                                    );
                                }),
                            ))
                            .child({
                                let pid_settings = project_id.to_string();
                                project_tab_item(
                                    "project-tab-settings",
                                    IconName::Settings,
                                    "설정",
                                    tab == ProjectTab::Settings,
                                    theme,
                                    cx.listener(move |this, _, _, cx| {
                                        this.open_project_settings_tab(pid_settings.clone(), cx);
                                    }),
                                )
                            }),
                    )
                    .when_some(repo_summary, |row, repos| {
                        row.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .pb_2()
                                .font_family(theme.typography.mono_family.clone())
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child(repos),
                        )
                    }),
            );

        let body: AnyElement = match tab {
            ProjectTab::Chat => {
                render_chat_view(self, profile, &self.chat_composer_input, cx)
            }
            ProjectTab::Board => {
                if let Some(proj) = project {
                    render_project_board_view(self, profile, proj, &self.board_reply_input, cx)
                } else {
                    let msg = if self.chat_state.projects_loading {
                        "프로젝트 정보를 불러오는 중이에요…"
                    } else {
                        "선택한 프로젝트 정보를 찾을 수 없어요."
                    };
                    v_flex()
                        .flex_1()
                        .p_6()
                        .child(
                            div()
                                .rounded_xl()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.surface)
                                .p_5()
                                .text_sm()
                                .text_color(palette.text_muted)
                                .child(msg),
                        )
                        .into_any_element()
                }
            }
            ProjectTab::Tickets => {
                if let Some(proj) = project {
                    render_tickets_view(
                        self,
                        profile,
                        Some(proj),
                        &self.tickets_search_input,
                        cx,
                    )
                } else {
                    v_flex()
                        .flex_1()
                        .p_6()
                        .child(
                            div()
                                .rounded_xl()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.surface)
                                .p_5()
                                .text_sm()
                                .text_color(palette.text_muted)
                                .child("선택한 프로젝트 정보를 찾을 수 없어요."),
                        )
                        .into_any_element()
                }
            }
            ProjectTab::Blocked => {
                if let Some(proj) = project {
                    render_blocked_view(
                        self,
                        profile,
                        Some(proj),
                        &self.blocked_reply_input,
                        &self.blocked_steer_input,
                        &self.blocked_switch_note_input,
                        cx,
                    )
                } else {
                    v_flex()
                        .flex_1()
                        .p_6()
                        .child(
                            div()
                                .rounded_xl()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.surface)
                                .p_5()
                                .text_sm()
                                .text_color(palette.text_muted)
                                .child("선택한 프로젝트 정보를 찾을 수 없어요."),
                        )
                        .into_any_element()
                }
            }
            ProjectTab::Milestones => {
                if let Some(proj) = project {
                    render_milestones_view(
                        self,
                        profile,
                        None,
                        Some(proj),
                        &self.board_reply_input,
                        &self.dev_port_input,
                        cx,
                    )
                } else {
                    v_flex()
                        .flex_1()
                        .p_6()
                        .child(
                            div()
                                .rounded_xl()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.surface)
                                .p_5()
                                .text_sm()
                                .text_color(palette.text_muted)
                                .child("선택한 프로젝트 정보를 찾을 수 없어요."),
                        )
                        .into_any_element()
                }
            }
            ProjectTab::Settings => {
                if let Some(proj) = project {
                    render_project_settings_view(self, proj, theme, cx)
                } else {
                    v_flex()
                        .flex_1()
                        .p_6()
                        .child(
                            div()
                                .rounded_xl()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.surface)
                                .p_5()
                                .text_sm()
                                .text_color(palette.text_muted)
                                .child("선택한 프로젝트 정보를 찾을 수 없어요."),
                        )
                        .into_any_element()
                }
            }
        };

        v_flex()
            .flex_1()
            .h_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn render_onboarding(&self, theme: &TpTheme, cx: &mut Context<Self>) -> AnyElement {
        let palette = theme.palette;
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                v_flex()
                    .w(rems(32.))
                    .max_w_full()
                    .gap_4()
                    .rounded_xl()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_7()
                    .child(
                        div()
                            .text_xl()
                            .font_bold()
                            .text_color(palette.text_main)
                            .child("toothpaste 데스크톱 시작하기"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(palette.text_muted)
                            .child("연결할 ticket-pilot 서버 프로필을 추가하면 여러 서버의 알림·채팅을 통합 수신함에서 한눈에 볼 수 있어요."),
                    )
                    .child(
                        h_flex()
                            .pt_1()
                            .child(
                                Button::new("onboarding-add-profile")
                                    .primary()
                                    .icon(IconName::Plus)
                                    .label("서버 프로필 추가")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_add_profile_modal(window, cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_web_route_view(
        &self,
        profile: Option<&ServerProfile>,
        label: &str,
        hash: &str,
        theme: &TpTheme,
    ) -> AnyElement {
        let palette = theme.palette;
        let web_url = profile.map(|p| profile_web_url(p, Some(hash)));

        v_flex()
            .flex_1()
            .p_6()
            .child(
                v_flex()
                    .w_full()
                    .max_w(rems(46.))
                    .mx_auto()
                    .gap_4()
                    .rounded_xl()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_6()
                    .child(
                        h_flex()
                            .gap_2p5()
                            .items_center()
                            .child(
                                div()
                                    .text_xl()
                                    .font_bold()
                                    .text_color(palette.text_main)
                                    .child(label.to_string()),
                            )
                            .when_some(profile, |row, p| {
                                row.child(server_color_badge(p.display_name(), p.color, &palette))
                            }),
                    )
                    .child(
                        div()
                            .font_family(theme.typography.mono_family.clone())
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child(hash.to_string()),
                    )
                    .when_some(web_url, |col, url| {
                        col.child(
                            h_flex().pt_1().child(
                                Button::new("web-route-open")
                                    .primary()
                                    .icon(IconName::ExternalLink)
                                    .label("웹에서 열기")
                                    .on_click(move |_, _, cx| {
                                        cx.open_url(&url);
                                    }),
                            ),
                        )
                    }),
            )
            .into_any_element()
    }
}

fn project_tab_item(
    id: impl Into<gpui_kit::ElementId>,
    icon: IconName,
    label: &str,
    active: bool,
    theme: &TpTheme,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let palette = theme.palette;
    h_flex()
        .id(id.into())
        .cursor_pointer()
        .items_center()
        .gap_1p5()
        .px_3()
        .pb_2p5()
        .pt_1()
        .border_b_2()
        .border_color(if active {
            palette.primary
        } else {
            gpui_kit::transparent_black()
        })
        .text_color(if active {
            palette.primary
        } else {
            palette.text_muted
        })
        .hover(|s| if active { s } else { s.text_color(palette.text_main) })
        .on_click(on_click)
        .child(Icon::new(icon).size(rems(1.0)))
        .child(
            div()
                .text_sm()
                .font_semibold()
                .child(label.to_string()),
        )
        .into_any_element()
}

fn sidebar_nav_item(
    id: impl Into<gpui_kit::ElementId>,
    icon: IconName,
    label: &str,
    active: bool,
    trailing: Option<AnyElement>,
    theme: &TpTheme,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let palette = theme.palette;
    h_flex()
        .id(id.into())
        .cursor_pointer()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2p5()
        .rounded_lg()
        .px_3()
        .py_1p5()
        .bg(if active {
            palette.primary_scale.s50
        } else {
            gpui_kit::transparent_black()
        })
        .text_color(if active {
            palette.primary
        } else {
            palette.text_main
        })
        .hover(|s| if active { s } else { s.bg(palette.grey.s50) })
        .on_click(on_click)
        .child(
            h_flex()
                .gap_2p5()
                .items_center()
                .child(Icon::new(icon).size(rems(1.1)))
                .child(div().text_sm().font_medium().child(label.to_string())),
        )
        .when_some(trailing, |row, el| row.child(el))
        .into_any_element()
}

fn render_sidebar_more_trigger(
    more: &SidebarMoreIndicator,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let highlighted = more.active || more.open;
    let tooltip = more.tooltip();
    let label = more.display_label();
    let trailing: Option<AnyElement> = if more.gardener_pending > 0 {
        Some(pill_badge(
            more.gardener_pending.to_string(),
            PillTone::Warning,
            &palette,
            None,
        ))
    } else if more.badge_tone() == Some(PillTone::Info) {
        Some(pill_badge("새 버전", PillTone::Info, &palette, None))
    } else {
        None
    };

    h_flex()
        .id("nav-more")
        .cursor_pointer()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2p5()
        .rounded_lg()
        .px_3()
        .py_1p5()
        .bg(if highlighted {
            palette.primary_scale.s50
        } else {
            gpui_kit::transparent_black()
        })
        .text_color(if highlighted {
            palette.primary
        } else {
            palette.text_main
        })
        .hover(|s| if highlighted { s } else { s.bg(palette.grey.s50) })
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_more_menu(window, cx);
        }))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2p5()
                .items_center()
                .child(Icon::new(IconName::Ellipsis).size(rems(1.1)))
                .child(div().truncate().text_sm().font_medium().child(label)),
        )
        .when_some(trailing, |row, el| row.child(el))
        .into_any_element()
}

fn apply_active_profile_meta_probe(
    store: &ProfileStore,
    active_profile_id: Option<&str>,
    profile_id: &str,
    expected_url: Option<&str>,
    probe: ServerMetaProbe,
) -> bool {
    if active_profile_id != Some(profile_id) {
        return false;
    }
    let (meta, legacy) = match probe {
        ServerMetaProbe::Ok(m) => (Some(m), false),
        ServerMetaProbe::Legacy => (None, true),
    };
    let changed = store.get(profile_id).is_some_and(|existing| {
        expected_url.is_none_or(|url| existing.url == url)
            && (existing.meta != meta || existing.meta_legacy != legacy)
    });
    changed && store.update_meta(profile_id, meta, legacy).is_ok()
}

fn build_profile_inputs(store: &ProfileStore) -> Vec<MultiInboxProfileInput> {
    store
        .profiles()
        .into_iter()
        .map(|profile| {
            let token = store.token(&profile.id).ok().flatten();
            MultiInboxProfileInput::new(profile, token)
        })
        .collect()
}

async fn probe_server_async(
    http: reqwest::Client,
    normalized_url: String,
    existing_token: Option<String>,
) -> Result<ProbeOutcome, String> {
    let probe_client = TpClient::with_http_client(
        ApiClientConfig::new(normalized_url.clone(), existing_token.clone()),
        http,
    )
    .map_err(|e| e.to_string())?;

    let meta_probe = probe_client.fetch_meta().await.map_err(|e| e.to_string())?;

    let mut local_no_auth = false;
    let mut probed_login = None;
    let mut token_cleared = false;
    if let Ok(outcome) = probe_client.lan_me().await {
        match outcome {
            LanMeOutcome::Authenticated(me) => {
                local_no_auth = me.local;
                probed_login = me.login;
            }
            LanMeOutcome::Unauthenticated => {
                if existing_token.is_some() {
                    token_cleared = true;
                }
            }
        }
    }

    match meta_probe {
        ServerMetaProbe::Ok(meta) => Ok(ProbeOutcome {
            url: normalized_url,
            meta: Some(meta),
            meta_legacy: false,
            local_no_auth,
            probed_login,
            token_cleared,
        }),
        ServerMetaProbe::Legacy => Ok(ProbeOutcome {
            url: normalized_url,
            meta: None,
            meta_legacy: true,
            local_no_auth,
            probed_login,
            token_cleared,
        }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InboxAutomationsTarget {
    List,
    Runs,
    Detail { routine_id: String },
    RunDetail { routine_id: String, run_id: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InboxRouteEffect {
    None,
    ClearBoardProjectFilter,
    Settings,
    Start,
    Update,
    Automations(InboxAutomationsTarget),
    Gardener { repo: String },
    MonitoringMetrics(MetricsSubTab),
    MonitoringHistory { scope: String },
    Monitoring(MonitoringSection),
    Office,
    Help,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InboxRoutePlan {
    route: NavRoute,
    effect: InboxRouteEffect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InboxNavigationTransition {
    ExternalUrl(String),
    Route(InboxRoutePlan),
}

fn plan_inbox_route_transition(destination: InboxDestination) -> InboxNavigationTransition {
    match destination {
        InboxDestination::ExternalUrl(url) => InboxNavigationTransition::ExternalUrl(url),
        InboxDestination::BoardTicket {
            ticket_key,
            ticket_gid,
            project_id,
            ..
        } => InboxNavigationTransition::Route(InboxRoutePlan {
            route: NavRoute::Board {
                ticket_key,
                ticket_gid,
                project_id,
            },
            effect: InboxRouteEffect::ClearBoardProjectFilter,
        }),
        InboxDestination::Chat {
            project_id,
            conversation_id,
            ..
        } => InboxNavigationTransition::Route(InboxRoutePlan {
            route: NavRoute::Project {
                project_id,
                tab: ProjectTab::Chat,
                conversation_id,
            },
            effect: InboxRouteEffect::None,
        }),
        InboxDestination::WebRoute { tab, sub, hash } => {
            let (route, effect) =
                if tab == "settings" || hash == "#settings" || hash.starts_with("#settings/") {
                    (NavRoute::Settings, InboxRouteEffect::Settings)
                } else if tab == "start" || hash == "#start" {
                    (NavRoute::Start, InboxRouteEffect::Start)
                } else if tab == "update" || hash == "#update" {
                    (NavRoute::Update, InboxRouteEffect::Update)
                } else if tab == "milestones"
                    || hash == "#milestones"
                    || hash.starts_with("#milestones/")
                {
                    let decoded = decode_hash_segment(sub.trim());
                    let gid = (!decoded.is_empty()).then_some(decoded);
                    (NavRoute::Milestones { milestone_gid: gid }, InboxRouteEffect::None)
                } else if tab == "release" || hash == "#release" {
                    (NavRoute::Release, InboxRouteEffect::None)
                } else if tab == "automations"
                    || hash == "#automations"
                    || hash.starts_with("#automations/")
                {
                    let segs: Vec<String> = sub
                        .split('/')
                        .filter(|s| !s.is_empty())
                        .map(decode_hash_segment)
                        .collect();
                    let target = match segs.as_slice() {
                        [first] if first == "runs" => InboxAutomationsTarget::Runs,
                        [rid, second, run_str] if second == "runs" => {
                            if let Ok(run_id) = run_str.parse::<i64>() {
                                InboxAutomationsTarget::RunDetail {
                                    routine_id: rid.clone(),
                                    run_id,
                                }
                            } else {
                                InboxAutomationsTarget::Detail {
                                    routine_id: rid.clone(),
                                }
                            }
                        }
                        [rid] if rid != "new" && rid != "system" => {
                            InboxAutomationsTarget::Detail {
                                routine_id: rid.clone(),
                            }
                        }
                        _ => InboxAutomationsTarget::List,
                    };
                    (NavRoute::Automations, InboxRouteEffect::Automations(target))
                } else if tab == "gardener"
                    || hash == "#gardener"
                    || hash.starts_with("#gardener/")
                {
                    let repo = decode_hash_segment(sub.trim());
                    (NavRoute::Gardener, InboxRouteEffect::Gardener { repo })
                } else if tab == "monitoring" || hash == "#monitoring" {
                    (
                        NavRoute::Monitoring(MonitoringSection::Hub),
                        InboxRouteEffect::None,
                    )
                } else if tab == "metrics" || hash == "#metrics" || hash.starts_with("#metrics/") {
                    let metrics_tab = match sub.trim() {
                        "weekly" => MetricsSubTab::Trend,
                        "comparison" => MetricsSubTab::Comparison,
                        "ci-cd" => MetricsSubTab::CiCd,
                        "chat-compactions" => MetricsSubTab::ChatCompactions,
                        _ => MetricsSubTab::Overview,
                    };
                    (
                        NavRoute::Monitoring(MonitoringSection::Metrics),
                        InboxRouteEffect::MonitoringMetrics(metrics_tab),
                    )
                } else if tab == "model-eval"
                    || hash == "#model-eval"
                    || hash.starts_with("#model-eval/")
                {
                    (
                        NavRoute::Monitoring(MonitoringSection::ModelEval),
                        InboxRouteEffect::Monitoring(MonitoringSection::ModelEval),
                    )
                } else if tab == "dispatch" || hash == "#dispatch" {
                    (
                        NavRoute::Monitoring(MonitoringSection::Dispatch),
                        InboxRouteEffect::Monitoring(MonitoringSection::Dispatch),
                    )
                } else if tab == "reviews" || hash == "#reviews" {
                    (
                        NavRoute::Monitoring(MonitoringSection::Reviews),
                        InboxRouteEffect::Monitoring(MonitoringSection::Reviews),
                    )
                } else if tab == "deploy" || hash == "#deploy" {
                    (
                        NavRoute::Monitoring(MonitoringSection::Deploy),
                        InboxRouteEffect::Monitoring(MonitoringSection::Deploy),
                    )
                } else if tab == "cleanup" || hash == "#cleanup" {
                    (
                        NavRoute::Monitoring(MonitoringSection::Cleanup),
                        InboxRouteEffect::Monitoring(MonitoringSection::Cleanup),
                    )
                } else if tab == "log" || hash == "#log" {
                    (
                        NavRoute::Monitoring(MonitoringSection::Log),
                        InboxRouteEffect::Monitoring(MonitoringSection::Log),
                    )
                } else if tab == "jobs"
                    || tab == "system-jobs"
                    || hash == "#jobs"
                    || hash.starts_with("#jobs/")
                {
                    (
                        NavRoute::Monitoring(MonitoringSection::SystemJobs),
                        InboxRouteEffect::Monitoring(MonitoringSection::SystemJobs),
                    )
                } else if tab == "history" || hash == "#history" || hash.starts_with("#history/") {
                    let scope = decode_hash_segment(sub.trim());
                    (
                        NavRoute::Monitoring(MonitoringSection::SettingsHistory),
                        InboxRouteEffect::MonitoringHistory { scope },
                    )
                } else if tab == "office" || hash == "#office" {
                    (NavRoute::Office, InboxRouteEffect::Office)
                } else if tab == "help" || hash == "#help" {
                    (NavRoute::Help, InboxRouteEffect::Help)
                } else {
                    (NavRoute::WebRoute { label: tab, hash }, InboxRouteEffect::None)
                };
            InboxNavigationTransition::Route(InboxRoutePlan { route, effect })
        }
    }
}

fn sanitize_route_for_profile_switch(route: &NavRoute, reset_scoped_params: bool) -> NavRoute {
    if !reset_scoped_params {
        return route.clone();
    }
    match route {
        NavRoute::Board { .. } => NavRoute::Board {
            ticket_key: None,
            ticket_gid: None,
            project_id: None,
        },
        NavRoute::Milestones { .. } => NavRoute::Milestones {
            milestone_gid: None,
        },
        NavRoute::Blocked { .. } => NavRoute::Blocked {
            project_id: None,
            ticket_gid: None,
        },
        NavRoute::Project { .. } => NavRoute::Inbox,
        NavRoute::GlobalChat { .. } => NavRoute::GlobalChat {
            conversation_id: None,
        },
        NavRoute::Inbox
        | NavRoute::Tickets
        | NavRoute::Release
        | NavRoute::Office
        | NavRoute::Automations
        | NavRoute::Gardener
        | NavRoute::Monitoring(_)
        | NavRoute::Help
        | NavRoute::Start
        | NavRoute::Update
        | NavRoute::Settings
        | NavRoute::WebRoute { .. } => route.clone(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RouteEntryLoad {
    None,
    GlobalChat {
        conversation_id: Option<String>,
    },
    ProjectChat {
        project_id: String,
        conversation_id: Option<String>,
    },
    ProjectSettings {
        project_id: String,
    },
    BlockedTicket {
        project_id: Option<String>,
        ticket_gid: String,
    },
    Automations,
    Gardener,
    Monitoring(MonitoringSection),
    Office,
    Help,
    Settings,
    Start,
    Update,
}

fn plan_route_entry(route: &NavRoute) -> RouteEntryLoad {
    match route {
        NavRoute::GlobalChat { conversation_id } => RouteEntryLoad::GlobalChat {
            conversation_id: conversation_id.clone(),
        },
        NavRoute::Project {
            project_id,
            tab: ProjectTab::Chat,
            conversation_id,
        } => RouteEntryLoad::ProjectChat {
            project_id: project_id.clone(),
            conversation_id: conversation_id.clone(),
        },
        NavRoute::Project {
            project_id,
            tab: ProjectTab::Settings,
            ..
        } => RouteEntryLoad::ProjectSettings {
            project_id: project_id.clone(),
        },
        NavRoute::Blocked {
            project_id,
            ticket_gid: Some(ticket_gid),
        } => RouteEntryLoad::BlockedTicket {
            project_id: project_id.clone(),
            ticket_gid: ticket_gid.clone(),
        },
        NavRoute::Automations => RouteEntryLoad::Automations,
        NavRoute::Gardener => RouteEntryLoad::Gardener,
        NavRoute::Monitoring(sec) => RouteEntryLoad::Monitoring(*sec),
        NavRoute::Office => RouteEntryLoad::Office,
        NavRoute::Help => RouteEntryLoad::Help,
        NavRoute::Settings => RouteEntryLoad::Settings,
        NavRoute::Start => RouteEntryLoad::Start,
        NavRoute::Update => RouteEntryLoad::Update,
        NavRoute::Inbox
        | NavRoute::Board { .. }
        | NavRoute::Tickets
        | NavRoute::Blocked {
            ticket_gid: None, ..
        }
        | NavRoute::Milestones { .. }
        | NavRoute::Release
        | NavRoute::Project {
            tab:
                ProjectTab::Board
                | ProjectTab::Tickets
                | ProjectTab::Blocked
                | ProjectTab::Milestones,
            ..
        }
        | NavRoute::WebRoute { .. } => RouteEntryLoad::None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ModelEvalEntryPlan {
    fetch_live: bool,
    fetch_suites: bool,
    fetch_runs: bool,
    resume_poll: bool,
}

fn should_poll_model_eval(route: &NavRoute, state: &ModelEvalViewState) -> bool {
    matches!(route, NavRoute::Monitoring(MonitoringSection::ModelEval))
        && state.mode == ModelEvalMode::Benchmark
        && state.has_running_benchmark()
}

fn plan_model_eval_entry(route: &NavRoute, state: &ModelEvalViewState) -> ModelEvalEntryPlan {
    match state.mode {
        ModelEvalMode::Live => ModelEvalEntryPlan {
            fetch_live: true,
            fetch_suites: false,
            fetch_runs: false,
            resume_poll: should_poll_model_eval(route, state),
        },
        ModelEvalMode::Benchmark => ModelEvalEntryPlan {
            fetch_live: false,
            fetch_suites: true,
            fetch_runs: true,
            resume_poll: should_poll_model_eval(route, state),
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveRouteReload {
    None,
    GlobalChat,
    Automations,
    Gardener,
    Monitoring(MonitoringSection),
    Office,
    Help,
    Settings,
    Start,
    Update,
}

fn active_route_reload_plan(route: &NavRoute) -> ActiveRouteReload {
    match plan_route_entry(route) {
        RouteEntryLoad::GlobalChat { .. } => ActiveRouteReload::GlobalChat,
        RouteEntryLoad::Automations => ActiveRouteReload::Automations,
        RouteEntryLoad::Gardener => ActiveRouteReload::Gardener,
        RouteEntryLoad::Monitoring(sec) => ActiveRouteReload::Monitoring(sec),
        RouteEntryLoad::Office => ActiveRouteReload::Office,
        RouteEntryLoad::Help => ActiveRouteReload::Help,
        RouteEntryLoad::Settings => ActiveRouteReload::Settings,
        RouteEntryLoad::Start => ActiveRouteReload::Start,
        RouteEntryLoad::Update => ActiveRouteReload::Update,
        RouteEntryLoad::None
        | RouteEntryLoad::ProjectChat { .. }
        | RouteEntryLoad::ProjectSettings { .. }
        | RouteEntryLoad::BlockedTicket { .. } => ActiveRouteReload::None,
    }
}

fn finalize_chat_drafts_for_session_switch(
    chat_state: &mut ChatViewState,
    composer_text: &str,
    deleted_profile_id: Option<&str>,
) {
    if !chat_state.composer_sync.is_pending()
        && let Some(prev_key) = chat_state.active_draft_key.clone()
        && deleted_profile_id != Some(prev_key.profile_id.as_str())
    {
        let attachments = chat_state.draft_attachments.clone();
        chat_state
            .drafts
            .save_composer(prev_key, composer_text.to_string(), attachments);
    }
    chat_state.reset_for_profile_switch();
    if let Some(deleted_id) = deleted_profile_id {
        chat_state.drafts.remove_profile(deleted_id);
    }
}

fn apply_gardener_repo_selection(state: &mut GardenerViewState, repo: String) {
    state.selected_repo = repo;
    state.runs.clear();
    state.runs_total = 0;
    state.runs_loading_more = false;
    state.findings_data = None;
}

fn should_hydrate_builder_draft(
    messages: &[RoutineBuilderMessage],
    last_applied: Option<&RoutineDraft>,
    incoming: &RoutineDraft,
) -> bool {
    let has_assistant_success = messages
        .iter()
        .any(|m| m.role == "assistant" && m.text.is_some() && !m.failed);
    has_assistant_success && last_applied != Some(incoming)
}

fn blocked_scope_of_route(route: &NavRoute) -> Option<Option<&str>> {
    match route {
        NavRoute::Blocked { .. } => Some(None),
        NavRoute::Project {
            project_id,
            tab: ProjectTab::Blocked,
            ..
        } => Some(Some(project_id.as_str())),
        _ => None,
    }
}

pub(crate) fn clipboard_has_image(item: &ClipboardItem) -> bool {
    item.entries()
        .iter()
        .any(|entry| matches!(entry, ClipboardEntry::Image(_)))
}

pub(crate) fn extract_chat_clipboard_attachments(
    item: &ClipboardItem,
) -> (Vec<DraftAttachment>, Vec<PathBuf>) {
    let mut drafts: Vec<DraftAttachment> = Vec::new();
    let mut paths: Vec<PathBuf> = Vec::new();

    for entry in item.entries() {
        match entry {
            ClipboardEntry::Image(img_data) => {
                let ext = img_data.format.extension();
                let img_idx = drafts.len();
                let name = if img_idx == 0 {
                    format!("clipboard.{ext}")
                } else {
                    format!("clipboard-{img_idx}.{ext}")
                };
                drafts.push(DraftAttachment {
                    name,
                    content_type: img_data.format.mime_type().to_string(),
                    bytes: img_data.bytes.clone(),
                    is_image: true,
                });
            }
            ClipboardEntry::ExternalPaths(ext_paths) => {
                paths.extend(ext_paths.paths().iter().cloned());
            }
            ClipboardEntry::String(_) => {}
        }
    }

    (drafts, paths)
}

pub(crate) fn should_keep_in_tray_on_close(
    allow_close_quit: bool,
    minimize_to_tray: bool,
    tray_supported: bool,
) -> bool {
    !allow_close_quit && minimize_to_tray && tray_supported
}

fn apply_window_close_policy(
    allow_close_quit: bool,
    minimize_to_tray: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if should_keep_in_tray_on_close(
        allow_close_quit,
        minimize_to_tray,
        TrayController::is_supported(),
    ) {
        #[cfg(target_os = "macos")]
        {
            let _ = window;
            cx.hide();
        }
        #[cfg(target_os = "windows")]
        window.minimize_window();
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let _ = (window, cx);
        false
    } else {
        cx.quit();
        true
    }
}

/// Resolve a 1-based profile shortcut (`Cmd+1`..`Cmd+9` / `Ctrl+1`..`Ctrl+9`) to a target
/// profile ID. Returns `None` when out of range or when the target profile is already active.
pub(crate) fn resolve_profile_id_by_shortcut<'a>(
    profiles: &'a [MultiInboxProfileInput],
    active_profile_id: Option<&str>,
    one_based_index: usize,
) -> Option<&'a str> {
    if !(1..=9).contains(&one_based_index) {
        return None;
    }
    let target = profiles.get(one_based_index - 1)?;
    if active_profile_id == Some(target.profile.id.as_str()) {
        return None;
    }
    Some(target.profile.id.as_str())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtifactPreviewMode {
    InAppWebView,
    ExternalBrowser,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArtifactPreviewPlan {
    pub(crate) mode: ArtifactPreviewMode,
    pub(crate) fallback_notice: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WebViewOpenOutcome {
    Opened,
    FallbackToExternalBrowser { notice: String },
    Failed(String),
}

pub(crate) fn preview_content_kind_for_artifact(kind: HtmlArtifactKind) -> PreviewContentKind {
    match kind {
        HtmlArtifactKind::Html => PreviewContentKind::Html,
        HtmlArtifactKind::Svg => PreviewContentKind::Svg,
    }
}

pub(crate) fn validate_artifact_preview_size(advertised_size: u64) -> Result<(), String> {
    if advertised_size > HTML_ARTIFACT_MAX_BYTES {
        return Err(format!(
            "아티팩트 파일이 미리보기 크기 제한({})을 초과했어요. 다운로드 후 열어주세요.",
            format_artifact_size(HTML_ARTIFACT_MAX_BYTES)
        ));
    }
    Ok(())
}

pub(crate) fn artifact_preview_fallback_notice(err: &WebViewPreviewError) -> String {
    match err {
        WebViewPreviewError::UnsupportedPlatform => {
            "이 환경에서는 인앱 웹뷰를 지원하지 않아 외부 브라우저로 열었어요.".to_string()
        }
        WebViewPreviewError::RuntimeUnavailable(_) => {
            "시스템 웹뷰 런타임을 찾을 수 없어 외부 브라우저로 열었어요.".to_string()
        }
        WebViewPreviewError::WindowCreationFailed(_)
        | WebViewPreviewError::InitializationFailed(_)
        | WebViewPreviewError::RenderFailed(_) => {
            "인앱 웹뷰를 열지 못해 외부 브라우저로 열었어요.".to_string()
        }
    }
}

pub(crate) fn plan_in_app_artifact_preview(
    runtime_check: Result<(), WebViewPreviewError>,
) -> Result<ArtifactPreviewPlan, String> {
    match runtime_check {
        Ok(()) => Ok(ArtifactPreviewPlan {
            mode: ArtifactPreviewMode::InAppWebView,
            fallback_notice: None,
        }),
        Err(err) if err.should_fallback_to_external_browser() => Ok(ArtifactPreviewPlan {
            mode: ArtifactPreviewMode::ExternalBrowser,
            fallback_notice: Some(artifact_preview_fallback_notice(&err)),
        }),
        Err(err) => Err(format!("인앱 미리보기 초기화 실패: {err}")),
    }
}

pub(crate) fn resolve_webview_open_outcome(
    result: Result<(), WebViewPreviewError>,
) -> WebViewOpenOutcome {
    match result {
        Ok(()) => WebViewOpenOutcome::Opened,
        Err(err) if err.should_fallback_to_external_browser() => {
            WebViewOpenOutcome::FallbackToExternalBrowser {
                notice: artifact_preview_fallback_notice(&err),
            }
        }
        Err(err) => WebViewOpenOutcome::Failed(format!("인앱 미리보기 열기 실패: {err}")),
    }
}

pub(crate) fn write_artifact_browser_preview_file(
    name: &str,
    source: &str,
    kind: HtmlArtifactKind,
) -> Result<PathBuf, String> {
    let html = build_artifact_preview_html(source, kind);
    let safe_stem: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let ts = chrono::Utc::now().timestamp_millis();
    let path = std::env::temp_dir().join(format!("tp-artifact-{safe_stem}-{ts}.html"));
    std::fs::write(&path, html.as_bytes())
        .map_err(|err| format!("미리보기 임시 파일 생성 실패: {err}"))?;
    Ok(path)
}

pub(crate) fn write_temp_attachment_file(name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let input_path = std::path::Path::new(name);
    let raw_stem = input_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("attachment");
    let safe_stem: String = raw_stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe_ext = input_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            e.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
        })
        .filter(|e| !e.is_empty());
    let ts = chrono::Utc::now().timestamp_millis();
    let filename = match safe_ext {
        Some(ext) => format!("tp-attachment-{safe_stem}-{ts}.{ext}"),
        None => format!("tp-attachment-{safe_stem}-{ts}"),
    };
    let path = std::env::temp_dir().join(filename);
    std::fs::write(&path, bytes)
        .map_err(|err| format!("임시 파일 생성 실패: {err}"))?;
    Ok(path)
}

fn resolve_chat_attachment_target(
    project_viewer_open: bool,
    global_viewer_open: bool,
    route: &NavRoute,
) -> ImageViewerTarget {
    if project_viewer_open {
        ImageViewerTarget::ProjectChat
    } else if global_viewer_open || matches!(route, NavRoute::GlobalChat { .. }) {
        ImageViewerTarget::GlobalChat
    } else {
        ImageViewerTarget::ProjectChat
    }
}

fn cached_attachment_bytes_for_target<'a>(
    target: ImageViewerTarget,
    url: &str,
    chat_state: &'a ChatViewState,
    global_chat_state: &'a GlobalChatViewState,
) -> Option<&'a [u8]> {
    let (cached_images, viewer) = match target {
        ImageViewerTarget::ProjectChat => {
            (&chat_state.cached_images, chat_state.image_viewer.as_ref())
        }
        ImageViewerTarget::GlobalChat => (
            &global_chat_state.cached_images,
            global_chat_state.image_viewer.as_ref(),
        ),
    };
    if let Some(CachedAttachmentImage::Ready { bytes, .. }) = cached_images.get(url) {
        return Some(bytes.as_slice());
    }
    viewer.and_then(|v| {
        v.items
            .iter()
            .find(|entry| entry.url == url)
            .map(|entry| entry.bytes.as_slice())
    })
}

fn cached_attachment_image_for_target(
    target: ImageViewerTarget,
    url: &str,
    chat_state: &ChatViewState,
    global_chat_state: &GlobalChatViewState,
) -> Option<Arc<Image>> {
    match target {
        ImageViewerTarget::ProjectChat => match chat_state.cached_images.get(url) {
            Some(CachedAttachmentImage::Ready { image, .. }) => Some(image.clone()),
            _ => match chat_state.cached_svg_previews.get(url) {
                Some(CachedSvgPreview::Ready { image, .. }) => Some(image.clone()),
                _ => chat_state.image_viewer.as_ref().and_then(|viewer| {
                    viewer
                        .items
                        .iter()
                        .find(|entry| entry.url == url)
                        .map(|entry| entry.image.clone())
                }),
            },
        },
        ImageViewerTarget::GlobalChat => match global_chat_state.cached_images.get(url) {
            Some(CachedAttachmentImage::Ready { image, .. }) => Some(image.clone()),
            _ => match global_chat_state.cached_svg_previews.get(url) {
                Some(CachedSvgPreview::Ready { image, .. }) => Some(image.clone()),
                _ => global_chat_state.image_viewer.as_ref().and_then(|viewer| {
                    viewer
                        .items
                        .iter()
                        .find(|entry| entry.url == url)
                        .map(|entry| entry.image.clone())
                }),
            },
        },
    }
}

fn set_attachment_notice_for_target(
    target: ImageViewerTarget,
    notice: String,
    chat_state: &mut ChatViewState,
    global_chat_state: &mut GlobalChatViewState,
) {
    match target {
        ImageViewerTarget::ProjectChat => chat_state.attachment_notice = Some(notice),
        ImageViewerTarget::GlobalChat => global_chat_state.attachment_notice = Some(notice),
    }
}

fn set_attachment_error_for_target(
    target: ImageViewerTarget,
    error: String,
    chat_state: &mut ChatViewState,
    global_chat_state: &mut GlobalChatViewState,
) {
    match target {
        ImageViewerTarget::ProjectChat => chat_state.send_error = Some(error),
        ImageViewerTarget::GlobalChat => global_chat_state.action_error = Some(error),
    }
}

fn composer_image_paste_target(target: &TextInputTarget) -> Option<ImageViewerTarget> {
    match target {
        TextInputTarget::ChatComposer => Some(ImageViewerTarget::ProjectChat),
        TextInputTarget::GlobalChatComposer => Some(ImageViewerTarget::GlobalChat),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CopyTextNoticeSlot {
    Board,
    Tickets,
    Milestones,
    Release,
    GlobalChat,
    ProjectChat,
}

fn copy_text_notice_slot(route: &NavRoute) -> Option<CopyTextNoticeSlot> {
    match route {
        NavRoute::Board { .. }
        | NavRoute::Project {
            tab: ProjectTab::Board,
            ..
        } => Some(CopyTextNoticeSlot::Board),
        NavRoute::Tickets
        | NavRoute::Project {
            tab: ProjectTab::Tickets,
            ..
        } => Some(CopyTextNoticeSlot::Tickets),
        NavRoute::Milestones { .. }
        | NavRoute::Project {
            tab: ProjectTab::Milestones,
            ..
        } => Some(CopyTextNoticeSlot::Milestones),
        NavRoute::Release => Some(CopyTextNoticeSlot::Release),
        NavRoute::GlobalChat { .. } => Some(CopyTextNoticeSlot::GlobalChat),
        NavRoute::Project {
            tab: ProjectTab::Chat,
            ..
        } => Some(CopyTextNoticeSlot::ProjectChat),
        _ => None,
    }
}

fn resolve_ticket_card_navigation(
    ticket: Option<&tp_core::Ticket>,
    ticket_gid: String,
    ticket_key: String,
    current_board_project_filter: Option<&str>,
) -> (NavRoute, bool) {
    if let Some(t) = ticket
        && let Some(parent_gid) = t.parent_gid.as_deref().filter(|s| !s.is_empty())
        && (!tp_core::on_board(t)
            || (tp_core::is_milestone_ticket(&t.gid)
                && matches!(t.stage.as_str(), "collecting" | "ms_hold")))
    {
        return (
            NavRoute::Milestones {
                milestone_gid: Some(parent_gid.to_string()),
            },
            false,
        );
    }

    let clear_filter = current_board_project_filter.is_some_and(|filter| {
        ticket.and_then(|t| t.project_name.as_deref()) != Some(filter)
    });
    (
        NavRoute::Board {
            ticket_key: Some(ticket_key),
            ticket_gid: Some(ticket_gid),
            project_id: None,
        },
        clear_filter,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nav_route_hash_matches_web_routes() {
        assert_eq!(NavRoute::Inbox.hash(), "#inbox");
        assert_eq!(
            NavRoute::Board {
                ticket_key: None,
                ticket_gid: None,
                project_id: None
            }
            .hash(),
            "#board"
        );
        assert_eq!(
            NavRoute::Board {
                ticket_key: Some("TOOTHPASTE-375".to_string()),
                ticket_gid: Some("375".to_string()),
                project_id: None
            }
            .hash(),
            "#board/TOOTHPASTE-375"
        );
        assert_eq!(
            NavRoute::Project {
                project_id: "p1".to_string(),
                tab: ProjectTab::Chat,
                conversation_id: Some("c9".to_string())
            }
            .hash(),
            "#projects/p1/chat/c9"
        );
        assert_eq!(
            NavRoute::Project {
                project_id: "p1".to_string(),
                tab: ProjectTab::Chat,
                conversation_id: None
            }
            .hash(),
            "#projects/p1/chat"
        );
        assert_eq!(
            NavRoute::Project {
                project_id: "p1".to_string(),
                tab: ProjectTab::Board,
                conversation_id: None
            }
            .hash(),
            "#projects/p1/board"
        );
        assert_eq!(
            NavRoute::Project {
                project_id: String::new(),
                tab: ProjectTab::Chat,
                conversation_id: None
            }
            .hash(),
            "#projects"
        );
        assert_eq!(NavRoute::Settings.hash(), "#settings");
        assert_eq!(
            NavRoute::Milestones {
                milestone_gid: None
            }
            .hash(),
            "#milestones"
        );
        assert_eq!(
            NavRoute::Milestones {
                milestone_gid: Some("gh:acme/app#406".to_string())
            }
            .hash(),
            "#milestones/gh%3Aacme%2Fapp%23406"
        );
        assert_eq!(NavRoute::Release.hash(), "#release");
        assert_eq!(
            NavRoute::Project {
                project_id: "p1".to_string(),
                tab: ProjectTab::Milestones,
                conversation_id: None
            }
            .hash(),
            "#projects/p1/milestones"
        );
        assert_eq!(
            NavRoute::WebRoute {
                label: "마일스톤".to_string(),
                hash: "#milestones".to_string()
            }
            .hash(),
            "#milestones"
        );
    }

    #[test]
    fn nav_route_titlebar_label_summarizes_active_view() {
        let projects = vec![Project {
            id: "p1".to_string(),
            name: "toothpaste".to_string(),
            ..Default::default()
        }];

        assert_eq!(NavRoute::Inbox.titlebar_label(&projects), "수신함");
        assert_eq!(
            NavRoute::Board {
                ticket_key: None,
                ticket_gid: None,
                project_id: None
            }
            .titlebar_label(&projects),
            "보드"
        );
        assert_eq!(
            NavRoute::Board {
                ticket_key: Some("TOOTHPASTE-412".to_string()),
                ticket_gid: Some("412".to_string()),
                project_id: None
            }
            .titlebar_label(&projects),
            "보드 · TOOTHPASTE-412"
        );
        assert_eq!(
            NavRoute::Project {
                project_id: "p1".to_string(),
                tab: ProjectTab::Chat,
                conversation_id: None
            }
            .titlebar_label(&projects),
            "toothpaste · 채팅"
        );
        assert_eq!(
            NavRoute::Project {
                project_id: "p1".to_string(),
                tab: ProjectTab::Board,
                conversation_id: None
            }
            .titlebar_label(&projects),
            "toothpaste · 보드"
        );
        assert_eq!(
            NavRoute::Project {
                project_id: "unknown".to_string(),
                tab: ProjectTab::Chat,
                conversation_id: None
            }
            .titlebar_label(&projects),
            "unknown · 채팅"
        );
        assert_eq!(NavRoute::Settings.titlebar_label(&projects), "설정");
        assert_eq!(
            NavRoute::Milestones {
                milestone_gid: None
            }
            .titlebar_label(&projects),
            "마일스톤"
        );
        assert_eq!(
            NavRoute::Milestones {
                milestone_gid: Some("ms-1".to_string())
            }
            .titlebar_label(&projects),
            "마일스톤 상세"
        );
        assert_eq!(NavRoute::Release.titlebar_label(&projects), "배포");
        assert_eq!(
            NavRoute::Project {
                project_id: "p1".to_string(),
                tab: ProjectTab::Milestones,
                conversation_id: None
            }
            .titlebar_label(&projects),
            "toothpaste · 마일스톤"
        );
        assert_eq!(
            NavRoute::WebRoute {
                label: "마일스톤".to_string(),
                hash: "#milestones".to_string()
            }
            .titlebar_label(&projects),
            "마일스톤"
        );
    }

    #[test]
    fn blocked_scope_of_route_distinguishes_global_and_project_tabs() {
        let global_a = NavRoute::Blocked {
            project_id: None,
            ticket_gid: Some("t1".to_string()),
        };
        let global_b = NavRoute::Blocked {
            project_id: Some("p1".to_string()),
            ticket_gid: Some("t2".to_string()),
        };
        let proj_a = NavRoute::Project {
            project_id: "p1".to_string(),
            tab: ProjectTab::Blocked,
            conversation_id: None,
        };
        let proj_b = NavRoute::Project {
            project_id: "p2".to_string(),
            tab: ProjectTab::Blocked,
            conversation_id: None,
        };
        let proj_a_board = NavRoute::Project {
            project_id: "p1".to_string(),
            tab: ProjectTab::Board,
            conversation_id: None,
        };

        assert_eq!(blocked_scope_of_route(&global_a), Some(None));
        assert_eq!(blocked_scope_of_route(&global_b), Some(None));
        assert_eq!(blocked_scope_of_route(&proj_a), Some(Some("p1")));
        assert_eq!(blocked_scope_of_route(&proj_b), Some(Some("p2")));
        assert_ne!(
            blocked_scope_of_route(&proj_a),
            blocked_scope_of_route(&proj_b)
        );
        assert_ne!(
            blocked_scope_of_route(&global_a),
            blocked_scope_of_route(&proj_a)
        );
        assert_eq!(blocked_scope_of_route(&proj_a_board), None);
        assert_eq!(blocked_scope_of_route(&NavRoute::Inbox), None);
    }

    #[test]
    fn nav_route_automations_and_gardener_hash_and_labels() {
        let projects = Vec::new();
        assert_eq!(NavRoute::Automations.hash(), "#automations");
        assert_eq!(NavRoute::Gardener.hash(), "#gardener");
        assert_eq!(NavRoute::Start.hash(), "#start");
        assert_eq!(NavRoute::Update.hash(), "#update");
        assert_eq!(
            NavRoute::Project {
                project_id: "tp".to_string(),
                tab: ProjectTab::Settings,
                conversation_id: None,
            }
            .hash(),
            "#projects/tp/settings"
        );
        assert_eq!(NavRoute::Automations.titlebar_label(&projects), "자동화");
        assert_eq!(NavRoute::Gardener.titlebar_label(&projects), "정원사");
        assert_eq!(NavRoute::Start.titlebar_label(&projects), "시작하기");
        assert_eq!(NavRoute::Update.titlebar_label(&projects), "서버 업데이트");
    }

    #[test]
    fn apply_gardener_repo_selection_clears_stale_runs_and_findings() {
        use tp_core::GardenerRun;
        let mut state = GardenerViewState {
            selected_repo: "repo-a".to_string(),
            runs: vec![GardenerRun {
                id: 1,
                repo: "repo-a".to_string(),
                ..Default::default()
            }],
            runs_total: 1,
            findings_data: Some(GardenerFindingsResponse::default()),
            ..Default::default()
        };

        apply_gardener_repo_selection(&mut state, "repo-b".to_string());

        assert_eq!(state.selected_repo, "repo-b");
        assert!(state.runs.is_empty());
        assert_eq!(state.runs_total, 0);
        assert!(state.findings_data.is_none());
    }

    #[test]
    fn should_hydrate_builder_draft_requires_assistant_reply_and_change() {
        let initial = RoutineDraft {
            name: "아침 리포트".to_string(),
            prompt: "요약해줘".to_string(),
            ..Default::default()
        };
        let updated = RoutineDraft {
            name: "저녁 리포트".to_string(),
            prompt: "요약해줘".to_string(),
            ..Default::default()
        };
        let user_only = vec![RoutineBuilderMessage {
            id: 1,
            chat_id: "c1".to_string(),
            role: "user".to_string(),
            text: Some("저녁으로 바꿔줘".to_string()),
            ts: String::new(),
            failed: false,
            finished_at: None,
            agent: None,
        }];
        let failed_assistant = vec![RoutineBuilderMessage {
            id: 2,
            chat_id: "c1".to_string(),
            role: "assistant".to_string(),
            text: Some("error".to_string()),
            ts: String::new(),
            failed: true,
            finished_at: None,
            agent: None,
        }];
        let ok_assistant = vec![RoutineBuilderMessage {
            id: 3,
            chat_id: "c1".to_string(),
            role: "assistant".to_string(),
            text: Some("변경했어요.".to_string()),
            ts: String::new(),
            failed: false,
            finished_at: None,
            agent: None,
        }];

        // No assistant reply yet -> never clobber form (even if draft differs from baseline).
        assert!(!should_hydrate_builder_draft(&[], Some(&initial), &updated));
        assert!(!should_hydrate_builder_draft(&user_only, Some(&initial), &updated));
        assert!(!should_hydrate_builder_draft(&failed_assistant, Some(&initial), &updated));
        // Assistant succeeded, but draft unchanged -> no-op.
        assert!(!should_hydrate_builder_draft(&ok_assistant, Some(&initial), &initial));
        // Assistant succeeded with a new draft -> hydrate.
        assert!(should_hydrate_builder_draft(&ok_assistant, Some(&initial), &updated));
        assert!(should_hydrate_builder_draft(&ok_assistant, None, &updated));
    }

    #[test]
    fn clipboard_has_image_distinguishes_images_from_text_only() {
        use gpui_kit::{ClipboardString, ExternalPaths, ImageFormat};

        let empty = ClipboardItem {
            entries: Vec::new(),
        };
        assert!(!clipboard_has_image(&empty));

        let text_only = ClipboardItem::new_string("hello world".to_string());
        assert!(!clipboard_has_image(&text_only));

        let paths_only = ClipboardItem {
            entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(
                [PathBuf::from("/tmp/sample.png")].into_iter().collect(),
            ))],
        };
        assert!(!clipboard_has_image(&paths_only));

        let image_only = ClipboardItem::new_image(&Image::from_bytes(
            ImageFormat::Png,
            vec![0x89, b'P', b'N', b'G'],
        ));
        assert!(clipboard_has_image(&image_only));

        let text_and_image = ClipboardItem {
            entries: vec![
                ClipboardEntry::String(ClipboardString::new("screenshot.png".to_string())),
                ClipboardEntry::Image(Image::from_bytes(
                    ImageFormat::Png,
                    vec![0x89, b'P', b'N', b'G'],
                )),
            ],
        };
        assert!(clipboard_has_image(&text_and_image));
    }

    #[test]
    fn extract_chat_clipboard_attachments_extracts_images_and_ignores_plain_text() {
        use gpui_kit::{ClipboardString, ExternalPaths, ImageFormat};

        let text_only = ClipboardItem::new_string("just text".to_string());
        let (drafts, paths) = extract_chat_clipboard_attachments(&text_only);
        assert!(drafts.is_empty());
        assert!(paths.is_empty());

        let mixed = ClipboardItem {
            entries: vec![
                ClipboardEntry::String(ClipboardString::new("caption".to_string())),
                ClipboardEntry::Image(Image::from_bytes(ImageFormat::Png, vec![1, 2, 3])),
                ClipboardEntry::Image(Image::from_bytes(ImageFormat::Jpeg, vec![4, 5])),
                ClipboardEntry::ExternalPaths(ExternalPaths(
                    [PathBuf::from("/tmp/doc.pdf")].into_iter().collect(),
                )),
            ],
        };
        let (drafts, paths) = extract_chat_clipboard_attachments(&mixed);
        assert_eq!(drafts.len(), 2);
        assert_eq!(drafts[0].name, "clipboard.png");
        assert_eq!(drafts[0].content_type, "image/png");
        assert_eq!(drafts[0].bytes, vec![1, 2, 3]);
        assert!(drafts[0].is_image);
        assert_eq!(drafts[1].name, "clipboard-1.jpg");
        assert_eq!(drafts[1].content_type, "image/jpeg");
        assert_eq!(drafts[1].bytes, vec![4, 5]);
        assert!(drafts[1].is_image);
        assert_eq!(paths, vec![PathBuf::from("/tmp/doc.pdf")]);
    }

    #[test]
    fn copied_code_block_state_tracks_active_key_and_ignores_stale_clear() {
        let mut state = CopiedCodeBlockState::default();
        assert_eq!(state.active_key(), None);
        assert!(!state.clear_if_generation(0));

        let gen1 = state.mark("chat-msg-0".to_string());
        assert_eq!(state.active_key(), Some("chat-msg-0"));

        let gen2 = state.mark("help-code-0-cli-1".to_string());
        assert_ne!(gen1, gen2);
        assert_eq!(state.active_key(), Some("help-code-0-cli-1"));

        // Stale timer from the first copy must not clear the newer state.
        assert!(!state.clear_if_generation(gen1));
        assert_eq!(state.active_key(), Some("help-code-0-cli-1"));

        // Matching timer clears the active key once.
        assert!(state.clear_if_generation(gen2));
        assert_eq!(state.active_key(), None);
        assert!(!state.clear_if_generation(gen2));

        // Reset invalidates pending generations.
        let gen3 = state.mark("chat-live-0".to_string());
        state.reset();
        assert_eq!(state.active_key(), None);
        assert!(!state.clear_if_generation(gen3));
    }

    #[test]
    fn should_keep_in_tray_on_close_respects_quit_override_and_tray_support() {
        // Cmd+W while minimize_to_tray is enabled and supported keeps resident in tray.
        assert!(should_keep_in_tray_on_close(false, true, true));
        // Cmd+Q sets allow_close_quit = true, so it always quits even with minimize_to_tray.
        assert!(!should_keep_in_tray_on_close(true, true, true));
        // Disabled setting or unsupported OS quits on close.
        assert!(!should_keep_in_tray_on_close(false, false, true));
        assert!(!should_keep_in_tray_on_close(false, true, false));
        assert!(!should_keep_in_tray_on_close(true, false, false));
    }

    #[test]
    fn resolve_profile_id_by_shortcut_handles_valid_out_of_range_and_active_noop() {
        use tp_core::ProfileColor;

        let make_input = |id: &str| {
            MultiInboxProfileInput::new(
                ServerProfile {
                    id: id.to_string(),
                    name: format!("Server {id}"),
                    url: format!("https://{id}.example.com"),
                    color: ProfileColor::Primary,
                    login: None,
                    meta: None,
                    meta_legacy: false,
                },
                None,
            )
        };

        let empty: Vec<MultiInboxProfileInput> = Vec::new();
        assert_eq!(resolve_profile_id_by_shortcut(&empty, None, 1), None);

        let profiles = vec![make_input("p1"), make_input("p2"), make_input("p3")];

        // Valid inactive indices select the matching 1-based profile.
        assert_eq!(resolve_profile_id_by_shortcut(&profiles, Some("p1"), 2), Some("p2"));
        assert_eq!(resolve_profile_id_by_shortcut(&profiles, Some("p1"), 3), Some("p3"));
        assert_eq!(resolve_profile_id_by_shortcut(&profiles, None, 1), Some("p1"));

        // Already active profile -> no-op.
        assert_eq!(resolve_profile_id_by_shortcut(&profiles, Some("p1"), 1), None);
        assert_eq!(resolve_profile_id_by_shortcut(&profiles, Some("p2"), 2), None);

        // Out-of-range indices -> no-op.
        assert_eq!(resolve_profile_id_by_shortcut(&profiles, Some("p1"), 0), None);
        assert_eq!(resolve_profile_id_by_shortcut(&profiles, Some("p1"), 4), None);
        assert_eq!(resolve_profile_id_by_shortcut(&profiles, Some("p1"), 9), None);
        assert_eq!(resolve_profile_id_by_shortcut(&profiles, Some("p1"), 10), None);

        // With 10 profiles, slots 1..=9 work and slot 10 is ignored.
        let ten_profiles: Vec<MultiInboxProfileInput> =
            (1..=10).map(|i| make_input(&format!("p{i}"))).collect();
        assert_eq!(
            resolve_profile_id_by_shortcut(&ten_profiles, Some("p1"), 9),
            Some("p9")
        );
        assert_eq!(
            resolve_profile_id_by_shortcut(&ten_profiles, Some("p1"), 10),
            None
        );
    }

    #[test]
    fn plan_inbox_route_transition_covers_deep_links_and_effects() {
        assert_eq!(
            plan_inbox_route_transition(InboxDestination::ExternalUrl(
                "https://example.com".to_string()
            )),
            InboxNavigationTransition::ExternalUrl("https://example.com".to_string())
        );

        assert_eq!(
            plan_inbox_route_transition(InboxDestination::BoardTicket {
                ticket_key: Some("TOOTHPASTE-452".to_string()),
                ticket_gid: Some("452".to_string()),
                project_id: Some("tp".to_string()),
                hash: "#board/TOOTHPASTE-452".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Board {
                    ticket_key: Some("TOOTHPASTE-452".to_string()),
                    ticket_gid: Some("452".to_string()),
                    project_id: Some("tp".to_string()),
                },
                effect: InboxRouteEffect::ClearBoardProjectFilter,
            })
        );

        assert_eq!(
            plan_inbox_route_transition(InboxDestination::Chat {
                project_id: "tp".to_string(),
                conversation_id: Some("c1".to_string()),
                hash: "#projects/tp/chat/c1".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Project {
                    project_id: "tp".to_string(),
                    tab: ProjectTab::Chat,
                    conversation_id: Some("c1".to_string()),
                },
                effect: InboxRouteEffect::None,
            })
        );

        // PR #425: Milestones deep-link resolves to NavRoute::Milestones (routed via set_route).
        assert_eq!(
            plan_inbox_route_transition(InboxDestination::WebRoute {
                tab: "milestones".to_string(),
                sub: "gh%3Aacme%2Fapp%23406".to_string(),
                hash: "#milestones/gh%3Aacme%2Fapp%23406".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Milestones {
                    milestone_gid: Some("gh:acme/app#406".to_string()),
                },
                effect: InboxRouteEffect::None,
            })
        );

        // PR #427: Gardener deep-link extracts decoded repo for shared repo-selection + refresh.
        assert_eq!(
            plan_inbox_route_transition(InboxDestination::WebRoute {
                tab: "gardener".to_string(),
                sub: "toothpaste".to_string(),
                hash: "#gardener/toothpaste".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Gardener,
                effect: InboxRouteEffect::Gardener {
                    repo: "toothpaste".to_string(),
                },
            })
        );

        // PR #429: Settings, Start, and Update resolve to Route plans (no early return before read-marking).
        assert_eq!(
            plan_inbox_route_transition(InboxDestination::WebRoute {
                tab: "settings".to_string(),
                sub: String::new(),
                hash: "#settings".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Settings,
                effect: InboxRouteEffect::Settings,
            })
        );
        assert_eq!(
            plan_inbox_route_transition(InboxDestination::WebRoute {
                tab: "start".to_string(),
                sub: String::new(),
                hash: "#start".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Start,
                effect: InboxRouteEffect::Start,
            })
        );
        assert_eq!(
            plan_inbox_route_transition(InboxDestination::WebRoute {
                tab: "update".to_string(),
                sub: String::new(),
                hash: "#update".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Update,
                effect: InboxRouteEffect::Update,
            })
        );

        // Automations sub-routes map to the shared open_automations_* targets.
        assert_eq!(
            plan_inbox_route_transition(InboxDestination::WebRoute {
                tab: "automations".to_string(),
                sub: "runs".to_string(),
                hash: "#automations/runs".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Automations,
                effect: InboxRouteEffect::Automations(InboxAutomationsTarget::Runs),
            })
        );
        assert_eq!(
            plan_inbox_route_transition(InboxDestination::WebRoute {
                tab: "automations".to_string(),
                sub: "r1/runs/42".to_string(),
                hash: "#automations/r1/runs/42".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Automations,
                effect: InboxRouteEffect::Automations(InboxAutomationsTarget::RunDetail {
                    routine_id: "r1".to_string(),
                    run_id: 42,
                }),
            })
        );
        assert_eq!(
            plan_inbox_route_transition(InboxDestination::WebRoute {
                tab: "automations".to_string(),
                sub: "r1".to_string(),
                hash: "#automations/r1".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Automations,
                effect: InboxRouteEffect::Automations(InboxAutomationsTarget::Detail {
                    routine_id: "r1".to_string(),
                }),
            })
        );
        assert_eq!(
            plan_inbox_route_transition(InboxDestination::WebRoute {
                tab: "metrics".to_string(),
                sub: "ci-cd".to_string(),
                hash: "#metrics/ci-cd".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Monitoring(MonitoringSection::Metrics),
                effect: InboxRouteEffect::MonitoringMetrics(MetricsSubTab::CiCd),
            })
        );
        assert_eq!(
            plan_inbox_route_transition(InboxDestination::WebRoute {
                tab: "history".to_string(),
                sub: "repo%3Atoothpaste".to_string(),
                hash: "#history/repo%3Atoothpaste".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Monitoring(MonitoringSection::SettingsHistory),
                effect: InboxRouteEffect::MonitoringHistory {
                    scope: "repo:toothpaste".to_string(),
                },
            })
        );
    }

    #[test]
    fn apply_active_profile_meta_probe_updates_stale_version_and_clears_compat_warning() {
        use std::collections::HashMap;
        use tp_core::{
            CompatibilityStatus, MemoryConfigBackend, MemoryTokenStore, ProfileColor,
            REQUIRED_CAPABILITIES,
        };

        let config = Arc::new(MemoryConfigBackend::new());
        let tokens = Arc::new(MemoryTokenStore::new());
        let store = ProfileStore::open(config.clone(), tokens.clone()).expect("open store");

        let stale_meta = ServerMeta {
            name: "tp-server".to_string(),
            version: "v0.7.0".to_string(),
            api_version: 1,
            mode: "server".to_string(),
            capabilities: REQUIRED_CAPABILITIES
                .iter()
                .map(|c| (*c).to_string())
                .collect(),
        };
        let saved = store
            .upsert(UpsertProfileInput {
                id: Some("srv-1".to_string()),
                name: "Prod".to_string(),
                url: "https://tp.example.com".to_string(),
                color: ProfileColor::Primary,
                token: Some("tok-1".to_string()),
                login: None,
                meta: Some(stale_meta),
                meta_legacy: Some(false),
            })
            .expect("upsert");

        // Before refresh: cached v0.7.0 vs app v0.7.1 triggers compatibility warning.
        let before_inputs = build_profile_inputs(&store);
        let before_summary = summarize_profile_switcher(
            &before_inputs,
            Some(&saved.id),
            &HashMap::new(),
            "0.7.1",
        );
        let before_report = before_summary.active_report.expect("active report");
        assert!(before_report.has_warning);
        assert_eq!(before_report.status, CompatibilityStatus::BackendOutdated);

        // Fresh /api/meta returns v0.7.1 -> persisted to store and clears warning.
        let fresh_meta = ServerMeta {
            name: "tp-server".to_string(),
            version: "v0.7.1".to_string(),
            api_version: 1,
            mode: "server".to_string(),
            capabilities: REQUIRED_CAPABILITIES
                .iter()
                .map(|c| (*c).to_string())
                .collect(),
        };
        assert!(apply_active_profile_meta_probe(
            &store,
            Some(&saved.id),
            &saved.id,
            Some("https://tp.example.com"),
            ServerMetaProbe::Ok(fresh_meta.clone()),
        ));

        // Identical meta is a no-op.
        assert!(!apply_active_profile_meta_probe(
            &store,
            Some(&saved.id),
            &saved.id,
            Some("https://tp.example.com"),
            ServerMetaProbe::Ok(fresh_meta.clone()),
        ));

        // Delayed response from a previous URL for the same profile is ignored.
        assert!(!apply_active_profile_meta_probe(
            &store,
            Some(&saved.id),
            &saved.id,
            Some("https://old.example.com"),
            ServerMetaProbe::Legacy,
        ));

        // Re-open store from persisted config to verify profiles.json persistence.
        let reloaded = ProfileStore::open(config, tokens).expect("reload store");
        let persisted = reloaded.get(&saved.id).expect("persisted profile");
        assert_eq!(persisted.meta, Some(fresh_meta));
        assert!(!persisted.meta_legacy);

        let after_inputs = build_profile_inputs(&reloaded);
        let after_summary = summarize_profile_switcher(
            &after_inputs,
            Some(&saved.id),
            &HashMap::new(),
            "0.7.1",
        );
        let after_report = after_summary.active_report.expect("active report");
        assert!(!after_report.has_warning);
        assert_eq!(after_report.status, CompatibilityStatus::Compatible);
    }

    #[test]
    fn apply_active_profile_meta_probe_ignores_delayed_response_after_profile_switch() {
        use tp_core::{MemoryConfigBackend, MemoryTokenStore, ProfileColor};

        let config = Arc::new(MemoryConfigBackend::new());
        let tokens = Arc::new(MemoryTokenStore::new());
        let store = ProfileStore::open(config, tokens).expect("open store");

        let meta_a = ServerMeta {
            name: "srv-a".to_string(),
            version: "v0.7.0".to_string(),
            api_version: 1,
            mode: "server".to_string(),
            capabilities: Vec::new(),
        };
        let meta_b = ServerMeta {
            name: "srv-b".to_string(),
            version: "v0.7.1".to_string(),
            api_version: 1,
            mode: "server".to_string(),
            capabilities: Vec::new(),
        };

        store
            .upsert(UpsertProfileInput {
                id: Some("p-a".to_string()),
                name: "A".to_string(),
                url: "https://a.example.com".to_string(),
                color: ProfileColor::Primary,
                token: None,
                login: None,
                meta: Some(meta_a.clone()),
                meta_legacy: Some(false),
            })
            .expect("upsert a");
        store
            .upsert(UpsertProfileInput {
                id: Some("p-b".to_string()),
                name: "B".to_string(),
                url: "https://b.example.com".to_string(),
                color: ProfileColor::Info,
                token: None,
                login: None,
                meta: Some(meta_b.clone()),
                meta_legacy: Some(false),
            })
            .expect("upsert b");

        // User switched to p-b; delayed response for p-a arrives and must be ignored.
        let delayed_from_a = ServerMeta {
            name: "srv-a".to_string(),
            version: "v0.6.0".to_string(),
            api_version: 1,
            mode: "server".to_string(),
            capabilities: Vec::new(),
        };
        assert!(!apply_active_profile_meta_probe(
            &store,
            Some("p-b"),
            "p-a",
            Some("https://a.example.com"),
            ServerMetaProbe::Ok(delayed_from_a),
        ));
        assert!(!apply_active_profile_meta_probe(
            &store,
            Some("p-b"),
            "p-a",
            Some("https://a.example.com"),
            ServerMetaProbe::Legacy,
        ));

        // Neither profile was overwritten by the stale response.
        assert_eq!(store.get("p-a").expect("p-a").meta, Some(meta_a));
        assert!(!store.get("p-a").expect("p-a").meta_legacy);
        assert_eq!(store.get("p-b").expect("p-b").meta, Some(meta_b));
        assert!(!store.get("p-b").expect("p-b").meta_legacy);
    }

    #[test]
    fn route_history_push_back_forward_and_deduplication() {
        let mut history = RouteHistory::default();
        assert!(!history.can_go_back());
        assert!(!history.can_go_forward());

        let inbox = NavRoute::Inbox;
        let board = NavRoute::Board {
            ticket_key: None,
            ticket_gid: None,
            project_id: None,
        };
        let ms_detail = NavRoute::Milestones {
            milestone_gid: Some("ms-1".to_string()),
        };

        // Pushing the same route is a no-op (no consecutive duplicates).
        history.push(&inbox, &inbox);
        assert!(!history.can_go_back());
        assert!(!history.can_go_forward());

        // Navigate Inbox -> Board -> Milestones(ms-1).
        history.push(&inbox, &board);
        history.push(&board, &ms_detail);
        assert!(history.can_go_back());
        assert!(!history.can_go_forward());
        assert_eq!(history.back_stack, vec![inbox.clone(), board.clone()]);

        // Back to Board, then back to Inbox.
        assert_eq!(history.go_back(&ms_detail), Some(board.clone()));
        assert!(history.can_go_back());
        assert!(history.can_go_forward());
        assert_eq!(history.forward_stack, vec![ms_detail.clone()]);

        assert_eq!(history.go_back(&board), Some(inbox.clone()));
        assert!(!history.can_go_back());
        assert!(history.can_go_forward());
        assert_eq!(history.go_back(&inbox), None);

        // Forward to Board, then forward to Milestones(ms-1).
        assert_eq!(history.go_forward(&inbox), Some(board.clone()));
        assert_eq!(history.go_forward(&board), Some(ms_detail.clone()));
        assert!(!history.can_go_forward());
        assert_eq!(history.go_forward(&ms_detail), None);
        assert_eq!(history.back_stack, vec![inbox, board]);
    }

    #[test]
    fn route_history_new_navigation_clears_forward_and_profile_clear_resets_both() {
        let mut history = RouteHistory::default();
        let inbox = NavRoute::Inbox;
        let board = NavRoute::Board {
            ticket_key: None,
            ticket_gid: None,
            project_id: None,
        };
        let release = NavRoute::Release;
        let settings = NavRoute::Settings;

        history.push(&inbox, &board);
        history.push(&board, &release);
        assert_eq!(history.go_back(&release), Some(board.clone()));
        assert!(history.can_go_forward());

        // Navigating to a new route clears forward_stack.
        history.push(&board, &settings);
        assert!(!history.can_go_forward());
        assert!(history.forward_stack.is_empty());
        assert_eq!(history.back_stack, vec![inbox, board]);

        // Clearing on profile switch empties both stacks.
        assert_eq!(history.go_back(&settings), Some(NavRoute::Board {
            ticket_key: None,
            ticket_gid: None,
            project_id: None,
        }));
        assert!(history.can_go_back());
        assert!(history.can_go_forward());
        history.clear();
        assert!(!history.can_go_back());
        assert!(!history.can_go_forward());
    }

    #[test]
    fn route_history_milestone_detail_back_uses_previous_route_or_falls_back_to_list() {
        let board = NavRoute::Board {
            ticket_key: None,
            ticket_gid: None,
            project_id: None,
        };
        let ms_list = NavRoute::Milestones {
            milestone_gid: None,
        };
        let ms_detail = NavRoute::Milestones {
            milestone_gid: Some("ms-42".to_string()),
        };

        // 1. Direct entry (empty back_stack) -> label is "← 마일스톤 목록" and falls back to list.
        let mut direct_history = RouteHistory::default();
        assert_eq!(direct_history.milestone_detail_back_label(), "← 마일스톤 목록");
        let (target, used_fallback) =
            direct_history.navigate_back_from_milestone_detail(&ms_detail);
        assert_eq!(target, ms_list);
        assert!(used_fallback);
        assert_eq!(direct_history.back_stack, vec![ms_detail.clone()]);

        // 2. Entered from Board -> label is "← 돌아가기" and pops back to Board.
        let mut from_board = RouteHistory::default();
        from_board.push(&board, &ms_detail);
        assert_eq!(from_board.milestone_detail_back_label(), "← 돌아가기");
        let (target, used_fallback) = from_board.navigate_back_from_milestone_detail(&ms_detail);
        assert_eq!(target, board);
        assert!(!used_fallback);
        assert_eq!(from_board.forward_stack, vec![ms_detail.clone()]);

        // 3. Entered from Milestones list -> label is "← 마일스톤 목록" and pops back to list.
        let mut from_list = RouteHistory::default();
        from_list.push(&ms_list, &ms_detail);
        assert_eq!(from_list.milestone_detail_back_label(), "← 마일스톤 목록");
        let (target, used_fallback) = from_list.navigate_back_from_milestone_detail(&ms_detail);
        assert_eq!(target, ms_list);
        assert!(!used_fallback);
        assert_eq!(from_list.forward_stack, vec![ms_detail]);
    }

    #[test]
    fn nav_route_more_menu_classification_matches_secondary_destinations() {
        assert!(!NavRoute::Inbox.is_more_menu_route());
        assert!(!NavRoute::Board {
            ticket_key: None,
            ticket_gid: None,
            project_id: None,
        }
        .is_more_menu_route());
        assert!(!NavRoute::Tickets.is_more_menu_route());
        assert!(!NavRoute::Blocked {
            project_id: None,
            ticket_gid: None,
        }
        .is_more_menu_route());
        assert_eq!(
            NavRoute::Milestones {
                milestone_gid: None,
            }
            .more_menu_active_label(),
            Some("마일스톤")
        );
        assert!(NavRoute::Milestones {
            milestone_gid: None,
        }
        .is_more_menu_route());
        assert_eq!(
            NavRoute::Milestones {
                milestone_gid: Some("ms-1".to_string()),
            }
            .more_menu_active_label(),
            Some("마일스톤")
        );
        assert!(!NavRoute::Release.is_more_menu_route());
        assert!(!NavRoute::Automations.is_more_menu_route());
        assert!(!NavRoute::Project {
            project_id: "p1".to_string(),
            tab: ProjectTab::Chat,
            conversation_id: None,
        }
        .is_more_menu_route());
        assert!(!NavRoute::Settings.is_more_menu_route());

        assert_eq!(NavRoute::Gardener.more_menu_active_label(), Some("정원사"));
        assert!(NavRoute::Gardener.is_more_menu_route());
        assert_eq!(NavRoute::Office.more_menu_active_label(), Some("작업실"));
        assert_eq!(
            NavRoute::Monitoring(MonitoringSection::Hub).more_menu_active_label(),
            Some("모니터링")
        );
        assert_eq!(
            NavRoute::Monitoring(MonitoringSection::Metrics).more_menu_active_label(),
            Some("모니터링")
        );
        assert_eq!(
            NavRoute::Monitoring(MonitoringSection::ModelEval).more_menu_active_label(),
            None
        );
        assert!(!NavRoute::Monitoring(MonitoringSection::ModelEval).is_more_menu_route());
        assert_eq!(
            NavRoute::Monitoring(MonitoringSection::ModelEval).hash(),
            "#model-eval"
        );
        assert_eq!(
            NavRoute::Monitoring(MonitoringSection::ModelEval).titlebar_label(&[]),
            "모니터링 · 모델 평가"
        );
        for (sec, hash, title) in [
            (MonitoringSection::Dispatch, "#dispatch", "모니터링 · 배차 담당"),
            (MonitoringSection::Deploy, "#deploy", "모니터링 · 배포 담당"),
            (MonitoringSection::Cleanup, "#cleanup", "모니터링 · 청소부"),
        ] {
            let route = NavRoute::Monitoring(sec);
            assert_eq!(route.more_menu_active_label(), Some("모니터링"));
            assert_eq!(route.hash(), hash);
            assert_eq!(route.titlebar_label(&[]), title);
        }
        assert_eq!(NavRoute::Help.more_menu_active_label(), Some("도움말"));
        assert_eq!(NavRoute::Start.more_menu_active_label(), Some("시작하기"));
        assert_eq!(NavRoute::Update.more_menu_active_label(), Some("업데이트"));
    }

    #[test]
    fn sanitize_route_and_reload_plan_handle_profile_switches() {
        let project_route = NavRoute::Project {
            project_id: "tp".to_string(),
            tab: ProjectTab::Chat,
            conversation_id: Some("c1".to_string()),
        };
        assert_eq!(
            sanitize_route_for_profile_switch(&project_route, true),
            NavRoute::Inbox
        );
        assert_eq!(
            sanitize_route_for_profile_switch(&project_route, false),
            project_route
        );

        assert_eq!(
            sanitize_route_for_profile_switch(
                &NavRoute::Board {
                    ticket_key: Some("TP-1".to_string()),
                    ticket_gid: Some("1".to_string()),
                    project_id: Some("tp".to_string()),
                },
                true,
            ),
            NavRoute::Board {
                ticket_key: None,
                ticket_gid: None,
                project_id: None,
            }
        );
        assert_eq!(
            sanitize_route_for_profile_switch(
                &NavRoute::Milestones {
                    milestone_gid: Some("m1".to_string()),
                },
                true,
            ),
            NavRoute::Milestones {
                milestone_gid: None,
            }
        );
        assert_eq!(
            sanitize_route_for_profile_switch(
                &NavRoute::Blocked {
                    project_id: Some("tp".to_string()),
                    ticket_gid: Some("1".to_string()),
                },
                true,
            ),
            NavRoute::Blocked {
                project_id: None,
                ticket_gid: None,
            }
        );

        // PR #432: Active route reload plan covers all non-SSE routes consistently.
        assert_eq!(
            active_route_reload_plan(&NavRoute::Automations),
            ActiveRouteReload::Automations
        );
        assert_eq!(
            active_route_reload_plan(&NavRoute::Gardener),
            ActiveRouteReload::Gardener
        );
        assert_eq!(
            active_route_reload_plan(&NavRoute::Monitoring(MonitoringSection::Metrics)),
            ActiveRouteReload::Monitoring(MonitoringSection::Metrics)
        );
        assert_eq!(
            active_route_reload_plan(&NavRoute::Monitoring(MonitoringSection::ModelEval)),
            ActiveRouteReload::Monitoring(MonitoringSection::ModelEval)
        );
        assert_eq!(
            plan_inbox_route_transition(InboxDestination::WebRoute {
                tab: "model-eval".to_string(),
                sub: String::new(),
                hash: "#model-eval".to_string(),
            }),
            InboxNavigationTransition::Route(InboxRoutePlan {
                route: NavRoute::Monitoring(MonitoringSection::ModelEval),
                effect: InboxRouteEffect::Monitoring(MonitoringSection::ModelEval),
            })
        );
        for (sec, tab, hash) in [
            (MonitoringSection::Dispatch, "dispatch", "#dispatch"),
            (MonitoringSection::Deploy, "deploy", "#deploy"),
            (MonitoringSection::Cleanup, "cleanup", "#cleanup"),
        ] {
            assert_eq!(
                plan_inbox_route_transition(InboxDestination::WebRoute {
                    tab: tab.to_string(),
                    sub: String::new(),
                    hash: hash.to_string(),
                }),
                InboxNavigationTransition::Route(InboxRoutePlan {
                    route: NavRoute::Monitoring(sec),
                    effect: InboxRouteEffect::Monitoring(sec),
                })
            );
        }
        assert_eq!(
            active_route_reload_plan(&NavRoute::Office),
            ActiveRouteReload::Office
        );
        assert_eq!(
            active_route_reload_plan(&NavRoute::Help),
            ActiveRouteReload::Help
        );
        assert_eq!(
            active_route_reload_plan(&NavRoute::Settings),
            ActiveRouteReload::Settings
        );
        assert_eq!(
            active_route_reload_plan(&NavRoute::Start),
            ActiveRouteReload::Start
        );
        assert_eq!(
            active_route_reload_plan(&NavRoute::Update),
            ActiveRouteReload::Update
        );
        assert_eq!(
            active_route_reload_plan(&NavRoute::Inbox),
            ActiveRouteReload::None
        );
    }

    #[test]
    fn finalize_chat_drafts_for_session_switch_does_not_resave_deleted_profile() {
        let p1_key = ChatDraftKey::new_draft("p1", "proj-1");
        let p2_key = ChatDraftKey::new_draft("p2", "proj-2");

        // Normal switch preserves p1's composer draft.
        let mut state = ChatViewState::default();
        state.active_draft_key = Some(p1_key.clone());
        state.composer_sync.clear_pending();
        state
            .drafts
            .save_composer(p2_key.clone(), "keep p2".to_string(), Vec::new());

        finalize_chat_drafts_for_session_switch(&mut state, "unsent p1 draft", None);
        assert_eq!(
            state.drafts.get(&p1_key).map(|d| d.text.as_str()),
            Some("unsent p1 draft")
        );
        assert_eq!(
            state.drafts.get(&p2_key).map(|d| d.text.as_str()),
            Some("keep p2")
        );
        assert!(state.active_draft_key.is_none());

        // PR #444: Deleting active profile p1 must not re-save p1's composer text and must drop all p1 drafts.
        state.active_draft_key = Some(p1_key.clone());
        state.composer_sync.clear_pending();
        finalize_chat_drafts_for_session_switch(&mut state, "deleted p1 draft", Some("p1"));
        assert!(state.drafts.get(&p1_key).is_none());
        assert_eq!(
            state.drafts.get(&p2_key).map(|d| d.text.as_str()),
            Some("keep p2")
        );
        assert!(state.active_draft_key.is_none());
    }

    #[test]
    fn artifact_preview_plan_uses_webview_when_available_and_falls_back_on_runtime_errors() {
        let ok_plan =
            plan_in_app_artifact_preview(Ok(())).expect("available runtime should plan webview");
        assert_eq!(ok_plan.mode, ArtifactPreviewMode::InAppWebView);
        assert!(ok_plan.fallback_notice.is_none());

        let linux_plan = plan_in_app_artifact_preview(Err(
            WebViewPreviewError::UnsupportedPlatform,
        ))
        .expect("unsupported platform should fall back to external browser");
        assert_eq!(linux_plan.mode, ArtifactPreviewMode::ExternalBrowser);
        assert!(
            linux_plan
                .fallback_notice
                .as_deref()
                .is_some_and(|msg| msg.contains("외부 브라우저"))
        );

        let missing_webview2_plan = plan_in_app_artifact_preview(Err(
            WebViewPreviewError::RuntimeUnavailable("WebView2 missing".to_string()),
        ))
        .expect("missing runtime should fall back to external browser");
        assert_eq!(
            missing_webview2_plan.mode,
            ArtifactPreviewMode::ExternalBrowser
        );
        assert!(
            missing_webview2_plan
                .fallback_notice
                .as_deref()
                .is_some_and(|msg| msg.contains("외부 브라우저"))
        );
    }

    #[test]
    fn webview_open_outcome_falls_back_to_external_browser_on_init_or_render_failure() {
        assert_eq!(resolve_webview_open_outcome(Ok(())), WebViewOpenOutcome::Opened);

        for err in [
            WebViewPreviewError::UnsupportedPlatform,
            WebViewPreviewError::RuntimeUnavailable("WebView2 not installed".to_string()),
            WebViewPreviewError::WindowCreationFailed("headless".to_string()),
            WebViewPreviewError::InitializationFailed("init failed".to_string()),
            WebViewPreviewError::RenderFailed("load_html failed".to_string()),
        ] {
            match resolve_webview_open_outcome(Err(err)) {
                WebViewOpenOutcome::FallbackToExternalBrowser { notice } => {
                    assert!(
                        notice.contains("외부 브라우저"),
                        "fallback notice should mention external browser: {notice}"
                    );
                }
                other => panic!("expected external browser fallback, got {other:?}"),
            }
        }
    }

    #[test]
    fn artifact_preview_size_validation_and_kind_mapping_work() {
        assert!(validate_artifact_preview_size(0).is_ok());
        assert!(validate_artifact_preview_size(HTML_ARTIFACT_MAX_BYTES).is_ok());
        let err = validate_artifact_preview_size(HTML_ARTIFACT_MAX_BYTES + 1)
            .expect_err("oversized artifact must be rejected");
        assert!(err.contains("크기 제한"));

        assert_eq!(
            preview_content_kind_for_artifact(HtmlArtifactKind::Html),
            PreviewContentKind::Html
        );
        assert_eq!(
            preview_content_kind_for_artifact(HtmlArtifactKind::Svg),
            PreviewContentKind::Svg
        );
    }

    #[test]
    fn write_artifact_browser_preview_file_writes_wrapped_svg_and_sanitizes_name() {
        let path = write_artifact_browser_preview_file(
            "chart/v1?.svg",
            "<svg viewBox=\"0 0 10 10\"></svg>",
            HtmlArtifactKind::Svg,
        )
        .expect("should write temp preview file");
        let content = std::fs::read_to_string(&path).expect("should read written file");
        let _ = std::fs::remove_file(&path);
        assert!(content.contains("<svg viewBox=\"0 0 10 10\"></svg>"));
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("filename");
        assert!(filename.starts_with("tp-artifact-chart_v1__svg-"));
        assert!(filename.ends_with(".html"));
    }

    #[test]
    fn write_temp_attachment_file_sanitizes_name_and_preserves_extension() {
        let path = write_temp_attachment_file("screen shot/1?.png", b"png-bytes")
            .expect("should write temp attachment file");
        let content = std::fs::read(&path).expect("should read written file");
        let _ = std::fs::remove_file(&path);
        assert_eq!(content, b"png-bytes");
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("filename");
        assert!(filename.starts_with("tp-attachment-1_-"));
        assert!(filename.ends_with(".png"));
    }

    #[test]
    fn global_chat_route_hash_titlebar_reload_and_sanitize() {
        let projects = Vec::new();
        let gc_root = NavRoute::GlobalChat {
            conversation_id: None,
        };
        let gc_sub = NavRoute::GlobalChat {
            conversation_id: Some("gc-123".to_string()),
        };
        assert_eq!(gc_root.hash(), "#chat");
        assert_eq!(gc_sub.hash(), "#chat/gc-123");
        assert_eq!(gc_root.titlebar_label(&projects), "전체 대화");
        assert_eq!(gc_sub.titlebar_label(&projects), "전체 대화");
        assert!(!gc_root.is_more_menu_route());
        assert_eq!(
            active_route_reload_plan(&gc_sub),
            ActiveRouteReload::GlobalChat
        );
        assert_eq!(
            sanitize_route_for_profile_switch(&gc_sub, true),
            NavRoute::GlobalChat {
                conversation_id: None
            }
        );
    }

    #[test]
    fn resolve_ticket_card_navigation_handles_milestone_subtasks_and_board_filter() {
        let mut subtask: tp_core::Ticket = serde_json::from_value(serde_json::json!({
            "gid": "sub-1",
            "key": "TP-101",
            "name": "하위 작업",
            "stage": "reviewed",
            "in_milestone": 1,
            "parent_gid": "ms-parent-1",
            "project_name": "toothpaste"
        }))
        .expect("subtask json");
        let (route, clear_filter) = resolve_ticket_card_navigation(
            Some(&subtask),
            subtask.gid.clone(),
            subtask.key.clone(),
            Some("other-proj"),
        );
        assert_eq!(
            route,
            NavRoute::Milestones {
                milestone_gid: Some("ms-parent-1".to_string()),
            }
        );
        assert!(!clear_filter);

        // Milestone PR ticket grouped as a milestone card on the board (collecting/ms_hold)
        // also renders its individual ticket card on the milestone detail screen.
        subtask.gid = "ms:ms-parent-1:bini59/toothpaste".to_string();
        subtask.in_milestone = Some(0);
        subtask.stage = "collecting".to_string();
        assert!(tp_core::on_board(&subtask));
        let (route, clear_filter) = resolve_ticket_card_navigation(
            Some(&subtask),
            subtask.gid.clone(),
            subtask.key.clone(),
            Some("other-proj"),
        );
        assert_eq!(
            route,
            NavRoute::Milestones {
                milestone_gid: Some("ms-parent-1".to_string()),
            }
        );
        assert!(!clear_filter);

        // Normal board ticket with a mismatched project filter clears the filter.
        let board_ticket: tp_core::Ticket = serde_json::from_value(serde_json::json!({
            "gid": "t-200",
            "key": "TP-200",
            "name": "보드 티켓",
            "stage": "reviewed",
            "project_name": "toothpaste"
        }))
        .expect("board ticket json");
        let (route, clear_filter) = resolve_ticket_card_navigation(
            Some(&board_ticket),
            board_ticket.gid.clone(),
            board_ticket.key.clone(),
            Some("other-proj"),
        );
        assert_eq!(
            route,
            NavRoute::Board {
                ticket_key: Some("TP-200".to_string()),
                ticket_gid: Some("t-200".to_string()),
                project_id: None,
            }
        );
        assert!(clear_filter);

        // Matching project filter is preserved.
        let (route, clear_filter) = resolve_ticket_card_navigation(
            Some(&board_ticket),
            board_ticket.gid.clone(),
            board_ticket.key.clone(),
            Some("toothpaste"),
        );
        assert_eq!(
            route,
            NavRoute::Board {
                ticket_key: Some("TP-200".to_string()),
                ticket_gid: Some("t-200".to_string()),
                project_id: None,
            }
        );
        assert!(!clear_filter);
    }

    #[test]
    fn global_chat_attachment_and_context_menu_routing_targets_global_state() {
        let project_route = NavRoute::Project {
            project_id: "p1".to_string(),
            tab: ProjectTab::Chat,
            conversation_id: None,
        };
        let global_route = NavRoute::GlobalChat {
            conversation_id: Some("gc-1".to_string()),
        };

        assert_eq!(
            resolve_chat_attachment_target(false, true, &project_route),
            ImageViewerTarget::GlobalChat
        );
        assert_eq!(
            resolve_chat_attachment_target(false, false, &global_route),
            ImageViewerTarget::GlobalChat
        );
        assert_eq!(
            resolve_chat_attachment_target(true, true, &global_route),
            ImageViewerTarget::ProjectChat
        );
        assert_eq!(
            resolve_chat_attachment_target(false, false, &project_route),
            ImageViewerTarget::ProjectChat
        );

        let mut chat_state = ChatViewState::default();
        let mut global_chat_state = GlobalChatViewState::default();

        let proj_bytes = b"project-png".to_vec();
        let proj_img = Arc::new(Image::from_bytes(ImageFormat::Png, proj_bytes.clone()));
        chat_state.cached_images.insert(
            "/shared.png".to_string(),
            CachedAttachmentImage::Ready {
                image: proj_img.clone(),
                bytes: proj_bytes.clone(),
            },
        );

        let global_bytes = b"global-png".to_vec();
        let global_img = Arc::new(Image::from_bytes(ImageFormat::Png, global_bytes.clone()));
        global_chat_state.cached_images.insert(
            "/shared.png".to_string(),
            CachedAttachmentImage::Ready {
                image: global_img.clone(),
                bytes: global_bytes.clone(),
            },
        );
        let viewer_bytes = b"global-viewer-only".to_vec();
        let viewer_img = Arc::new(Image::from_bytes(ImageFormat::Png, viewer_bytes.clone()));
        global_chat_state.image_viewer = Some(ImageViewerModal::new(
            vec![ImageViewerEntry::new(
                "/viewer-only.png".to_string(),
                "viewer-only.png".to_string(),
                viewer_img.clone(),
                viewer_bytes.clone(),
            )],
            0,
        ));

        assert_eq!(
            cached_attachment_bytes_for_target(
                ImageViewerTarget::GlobalChat,
                "/shared.png",
                &chat_state,
                &global_chat_state,
            ),
            Some(global_bytes.as_slice())
        );
        assert_eq!(
            cached_attachment_bytes_for_target(
                ImageViewerTarget::ProjectChat,
                "/shared.png",
                &chat_state,
                &global_chat_state,
            ),
            Some(proj_bytes.as_slice())
        );
        assert_eq!(
            cached_attachment_bytes_for_target(
                ImageViewerTarget::GlobalChat,
                "/viewer-only.png",
                &chat_state,
                &global_chat_state,
            ),
            Some(viewer_bytes.as_slice())
        );
        assert_eq!(
            cached_attachment_bytes_for_target(
                ImageViewerTarget::ProjectChat,
                "/viewer-only.png",
                &chat_state,
                &global_chat_state,
            ),
            None
        );

        let got_global_img = cached_attachment_image_for_target(
            ImageViewerTarget::GlobalChat,
            "/shared.png",
            &chat_state,
            &global_chat_state,
        )
        .expect("global image");
        assert_eq!(got_global_img.bytes, global_bytes);

        let global_svg_bytes = b"global-svg-raster".to_vec();
        let global_svg_img = Arc::new(Image::from_bytes(ImageFormat::Png, global_svg_bytes.clone()));
        global_chat_state.cached_svg_previews.insert(
            "/diagram.svg".to_string(),
            CachedSvgPreview::Ready {
                image: global_svg_img,
                width: 64,
                height: 64,
            },
        );
        let got_global_svg = cached_attachment_image_for_target(
            ImageViewerTarget::GlobalChat,
            "/diagram.svg",
            &chat_state,
            &global_chat_state,
        )
        .expect("global svg preview image");
        assert_eq!(got_global_svg.bytes, global_svg_bytes);
        assert!(
            cached_attachment_image_for_target(
                ImageViewerTarget::ProjectChat,
                "/diagram.svg",
                &chat_state,
                &global_chat_state,
            )
            .is_none()
        );

        let got_viewer_img = cached_attachment_image_for_target(
            ImageViewerTarget::GlobalChat,
            "/viewer-only.png",
            &chat_state,
            &global_chat_state,
        )
        .expect("global viewer image");
        assert_eq!(got_viewer_img.bytes, viewer_bytes);
        assert!(
            cached_attachment_image_for_target(
                ImageViewerTarget::ProjectChat,
                "/viewer-only.png",
                &chat_state,
                &global_chat_state,
            )
            .is_none()
        );

        set_attachment_notice_for_target(
            ImageViewerTarget::GlobalChat,
            "저장됨".to_string(),
            &mut chat_state,
            &mut global_chat_state,
        );
        assert_eq!(
            global_chat_state.attachment_notice.as_deref(),
            Some("저장됨")
        );
        assert!(chat_state.attachment_notice.is_none());

        set_attachment_error_for_target(
            ImageViewerTarget::GlobalChat,
            "열기 실패".to_string(),
            &mut chat_state,
            &mut global_chat_state,
        );
        assert_eq!(
            global_chat_state.action_error.as_deref(),
            Some("열기 실패")
        );
        assert!(chat_state.send_error.is_none());

        assert_eq!(
            copy_text_notice_slot(&global_route),
            Some(CopyTextNoticeSlot::GlobalChat)
        );
        assert_eq!(
            copy_text_notice_slot(&project_route),
            Some(CopyTextNoticeSlot::ProjectChat)
        );
        assert_eq!(
            composer_image_paste_target(&TextInputTarget::GlobalChatComposer),
            Some(ImageViewerTarget::GlobalChat)
        );
        assert_eq!(
            composer_image_paste_target(&TextInputTarget::ChatComposer),
            Some(ImageViewerTarget::ProjectChat)
        );
        assert_eq!(
            composer_image_paste_target(&TextInputTarget::GlobalChatRename),
            None
        );
    }

    #[test]
    fn route_entry_plan_covers_all_loader_routes_and_aligns_with_reload_plan() {
        assert_eq!(plan_route_entry(&NavRoute::Office), RouteEntryLoad::Office);
        assert_eq!(
            plan_route_entry(&NavRoute::Settings),
            RouteEntryLoad::Settings
        );
        assert_eq!(plan_route_entry(&NavRoute::Help), RouteEntryLoad::Help);
        assert_eq!(plan_route_entry(&NavRoute::Start), RouteEntryLoad::Start);
        assert_eq!(plan_route_entry(&NavRoute::Update), RouteEntryLoad::Update);
        assert_eq!(
            plan_route_entry(&NavRoute::Automations),
            RouteEntryLoad::Automations
        );
        assert_eq!(
            plan_route_entry(&NavRoute::Gardener),
            RouteEntryLoad::Gardener
        );
        for sec in [
            MonitoringSection::Hub,
            MonitoringSection::Metrics,
            MonitoringSection::ModelEval,
            MonitoringSection::Dispatch,
            MonitoringSection::Reviews,
            MonitoringSection::Deploy,
            MonitoringSection::Cleanup,
            MonitoringSection::Log,
            MonitoringSection::SystemJobs,
            MonitoringSection::SettingsHistory,
        ] {
            let route = NavRoute::Monitoring(sec);
            assert_eq!(plan_route_entry(&route), RouteEntryLoad::Monitoring(sec));
            assert_eq!(
                active_route_reload_plan(&route),
                ActiveRouteReload::Monitoring(sec)
            );
        }
        assert_eq!(
            plan_route_entry(&NavRoute::Project {
                project_id: "tp".to_string(),
                tab: ProjectTab::Settings,
                conversation_id: None,
            }),
            RouteEntryLoad::ProjectSettings {
                project_id: "tp".to_string(),
            }
        );
        assert_eq!(
            plan_route_entry(&NavRoute::Blocked {
                project_id: Some("tp".to_string()),
                ticket_gid: Some("t-1".to_string()),
            }),
            RouteEntryLoad::BlockedTicket {
                project_id: Some("tp".to_string()),
                ticket_gid: "t-1".to_string(),
            }
        );
        assert_eq!(
            plan_route_entry(&NavRoute::Blocked {
                project_id: None,
                ticket_gid: None,
            }),
            RouteEntryLoad::None
        );

        // DirectNavRoute converts cleanly to NavRoute without exposing loader-backed routes.
        assert_eq!(NavRoute::from(DirectNavRoute::Inbox), NavRoute::Inbox);
        assert_eq!(NavRoute::from(DirectNavRoute::Tickets), NavRoute::Tickets);
        assert_eq!(NavRoute::from(DirectNavRoute::Release), NavRoute::Release);
    }

    #[test]
    fn model_eval_back_forward_after_leave_view_reloads_and_resumes_polling() {
        let eval_route = NavRoute::Monitoring(MonitoringSection::ModelEval);
        let inbox_route = NavRoute::Inbox;
        let mut history = RouteHistory::default();

        // Start on ModelEval in Benchmark mode with an active running benchmark.
        let mut state = ModelEvalViewState::new();
        state.mode = ModelEvalMode::Benchmark;
        state.runs = vec![tp_core::ModelEvalRunSummary {
            id: 17,
            status: tp_core::ModelEvalRunStatus::Running,
            total_tasks: 8,
            completed_tasks: 3,
            ..Default::default()
        }];
        let t_suites = state.suites_req.begin();
        let t_runs = state.runs_req.begin();
        let t_poll = state.poll_slot.begin_with(Some(17));
        assert!(should_poll_model_eval(&eval_route, &state));

        // Leave ModelEval to Inbox -> leave_view aborts polling and invalidates in-flight slots.
        history.push(&eval_route, &inbox_route);
        state.leave_view();
        assert!(!state.suites_req.is_current(t_suites));
        assert!(!state.runs_req.is_current(t_runs));
        assert!(!state.poll_slot.is_current(t_poll));
        assert!(!should_poll_model_eval(&inbox_route, &state));

        // Navigate back to ModelEval -> apply_route plans Monitoring(ModelEval) entry load,
        // reloads suites+runs, and resumes benchmark polling.
        let back_route = history
            .go_back(&inbox_route)
            .expect("should pop ModelEval from back_stack");
        assert_eq!(back_route, eval_route);
        assert_eq!(
            plan_route_entry(&back_route),
            RouteEntryLoad::Monitoring(MonitoringSection::ModelEval)
        );
        assert_eq!(
            plan_model_eval_entry(&back_route, &state),
            ModelEvalEntryPlan {
                fetch_live: false,
                fetch_suites: true,
                fetch_runs: true,
                resume_poll: true,
            }
        );

        // Navigate forward to Inbox, leave again, then test Live mode re-entry via go_back.
        let fwd_route = history
            .go_forward(&back_route)
            .expect("should return to Inbox via forward_stack");
        assert_eq!(fwd_route, inbox_route);
        state.leave_view();
        state.mode = ModelEvalMode::Live;
        let back_live = history
            .go_back(&fwd_route)
            .expect("should return to ModelEval again");
        assert_eq!(
            plan_model_eval_entry(&back_live, &state),
            ModelEvalEntryPlan {
                fetch_live: true,
                fetch_suites: false,
                fetch_runs: false,
                resume_poll: false,
            }
        );

        // Also test navigating forward directly into ModelEval from Inbox (Inbox -> ModelEval -> back -> forward).
        let mut fwd_history = RouteHistory::default();
        fwd_history.push(&inbox_route, &eval_route);
        let back_to_inbox = fwd_history.go_back(&eval_route).expect("back to inbox");
        assert_eq!(back_to_inbox, inbox_route);
        state.leave_view();
        state.mode = ModelEvalMode::Benchmark;
        let forward_to_eval = fwd_history
            .go_forward(&back_to_inbox)
            .expect("forward to ModelEval");
        assert_eq!(forward_to_eval, eval_route);
        assert_eq!(
            plan_route_entry(&forward_to_eval),
            RouteEntryLoad::Monitoring(MonitoringSection::ModelEval)
        );
        assert_eq!(
            plan_model_eval_entry(&forward_to_eval, &state),
            ModelEvalEntryPlan {
                fetch_live: false,
                fetch_suites: true,
                fetch_runs: true,
                resume_poll: true,
            }
        );
    }

    #[test]
    fn unsaved_image_viewer_navigation_guard_arms_close_and_drops_blank_text_draft() {
        use crate::image_viewer::{AnnotationTool, ImageViewerEntry, ViewerPoint, ViewerSize};

        fn sample_modal() -> ImageViewerModal {
            let bytes = vec![1u8, 2, 3];
            let image = Arc::new(Image::from_bytes(ImageFormat::Png, bytes.clone()));
            let mut entry = ImageViewerEntry::new(
                "/attachments/sample.png".to_string(),
                "sample.png".to_string(),
                image,
                bytes,
            );
            entry.natural_size = Some(ViewerSize::new(200.0, 120.0));
            ImageViewerModal::new(vec![entry], 0)
        }

        // Absent modal or clean modal never blocks navigation.
        assert_eq!(
            try_guard_unsaved_image_viewer_modal(None),
            ImageViewerNavigationGuardOutcome {
                blocked: false,
                dropped_text_draft: false,
            }
        );
        let mut clean = sample_modal();
        assert_eq!(
            try_guard_unsaved_image_viewer_modal(Some(&mut clean)),
            ImageViewerNavigationGuardOutcome {
                blocked: false,
                dropped_text_draft: false,
            }
        );
        assert_eq!(clean.pending_action, None);

        // Whitespace-only text draft with no annotations is not unsaved and does not block.
        clean.select_tool(AnnotationTool::Text);
        assert!(clean.begin_text_draft(ViewerPoint::new(20.0, 20.0)).is_some());
        clean.update_text_draft("   ".to_string());
        assert_eq!(
            try_guard_unsaved_image_viewer_modal(Some(&mut clean)),
            ImageViewerNavigationGuardOutcome {
                blocked: false,
                dropped_text_draft: false,
            }
        );

        // Non-empty text draft blocks navigation and preserves the draft while arming Close.
        clean.update_text_draft("check here".to_string());
        assert_eq!(
            try_guard_unsaved_image_viewer_modal(Some(&mut clean)),
            ImageViewerNavigationGuardOutcome {
                blocked: true,
                dropped_text_draft: false,
            }
        );
        assert_eq!(clean.pending_action, Some(PendingViewerAction::Close));
        assert!(clean.has_text_draft_content());

        // Committed annotation + blank text draft blocks navigation, arms Close, and reports
        // dropped_text_draft so callers can clear/sync the GPUI TextareaState.
        let mut annotated = sample_modal();
        annotated.select_tool(AnnotationTool::Pen);
        assert!(annotated.begin_stroke(ViewerPoint::new(10.0, 10.0)));
        assert!(annotated.move_stroke(ViewerPoint::new(40.0, 30.0)));
        assert!(annotated.finish_stroke(Some(ViewerPoint::new(40.0, 30.0)), true));
        annotated.select_tool(AnnotationTool::Text);
        assert!(
            annotated
                .begin_text_draft(ViewerPoint::new(50.0, 50.0))
                .is_some()
        );
        annotated.update_text_draft("  ".to_string());
        assert_eq!(
            try_guard_unsaved_image_viewer_modal(Some(&mut annotated)),
            ImageViewerNavigationGuardOutcome {
                blocked: true,
                dropped_text_draft: true,
            }
        );
        assert_eq!(annotated.pending_action, Some(PendingViewerAction::Close));
        assert!(annotated.text_draft.is_none());
        assert_eq!(annotated.annotations.len(), 1);

        // Confirming discard clears edits so subsequent navigation is no longer blocked.
        assert_eq!(
            annotated.confirm_discard_pending(),
            Some(PendingViewerAction::Close)
        );
        assert_eq!(
            try_guard_unsaved_image_viewer_modal(Some(&mut annotated)),
            ImageViewerNavigationGuardOutcome {
                blocked: false,
                dropped_text_draft: false,
            }
        );
    }

    #[test]
    fn route_polls_run_activity_covers_board_and_milestones() {
        assert!(route_polls_run_activity(&NavRoute::Board {
            ticket_key: None,
            ticket_gid: None,
            project_id: None,
        }));
        assert!(route_polls_run_activity(&NavRoute::Project {
            project_id: "p1".to_string(),
            tab: ProjectTab::Board,
            conversation_id: None,
        }));
        assert!(route_polls_run_activity(&NavRoute::Project {
            project_id: "p1".to_string(),
            tab: ProjectTab::Milestones,
            conversation_id: None,
        }));
        assert!(route_polls_run_activity(&NavRoute::Milestones {
            milestone_gid: None,
        }));
        assert!(route_polls_run_activity(&NavRoute::Milestones {
            milestone_gid: Some("m1".to_string()),
        }));
        assert!(!route_polls_run_activity(&NavRoute::Blocked {
            project_id: None,
            ticket_gid: None,
        }));
        assert!(!route_polls_run_activity(&NavRoute::Settings));
    }

    #[test]
    fn plan_live_run_missing_target_waits_for_in_flight_done_and_finalizes_otherwise() {
        let mut live = tp_core::RunStreamState::new(42);
        live.running = true;
        live.connection = tp_core::RunStreamConnection::Live;

        assert_eq!(
            plan_live_run_missing_target(false, true, Some(&live), Some(42)),
            LiveRunMissingTargetAction::Clear
        );
        assert_eq!(
            plan_live_run_missing_target(true, true, Some(&live), Some(42)),
            LiveRunMissingTargetAction::WaitForStreamFinish
        );
        // Different run or no active stream should finalize instead of staying stuck.
        assert_eq!(
            plan_live_run_missing_target(true, true, Some(&live), Some(99)),
            LiveRunMissingTargetAction::FinalizeAndAbort
        );
        assert_eq!(
            plan_live_run_missing_target(true, false, Some(&live), Some(42)),
            LiveRunMissingTargetAction::FinalizeAndAbort
        );

        live.running = false;
        assert_eq!(
            plan_live_run_missing_target(true, true, Some(&live), Some(42)),
            LiveRunMissingTargetAction::FinalizeAndAbort
        );
    }

    #[test]
    fn selected_blocked_ticket_fingerprint_detects_resume_and_intervention_transitions() {
        let paused_dash = DashboardState {
            tickets: vec![tp_core::Ticket {
                gid: "g1".to_string(),
                stage: "blocked".to_string(),
                reply: Some("이어서 진행".to_string()),
                ..Default::default()
            }],
            runs: vec![tp_core::Run {
                id: 10,
                ticket_gid: "g1".to_string(),
                state: Some("active".to_string()),
                block_reason: Some("paused".to_string()),
                ws_status: Some("todo".to_string()),
                terminal: Some("100 /tmp/a.log".to_string()),
                updated_at: "2026-12-29T10:00:00Z".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let resumed_dash = DashboardState {
            tickets: vec![tp_core::Ticket {
                gid: "g1".to_string(),
                stage: "in_progress".to_string(),
                reply: None,
                ..Default::default()
            }],
            runs: vec![tp_core::Run {
                id: 10,
                ticket_gid: "g1".to_string(),
                state: Some("active".to_string()),
                block_reason: None,
                ws_status: Some("in-progress".to_string()),
                terminal: Some("200 /tmp/b.log".to_string()),
                updated_at: "2026-12-29T10:00:05Z".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let fp_paused = selected_blocked_ticket_fingerprint(Some(&paused_dash), "g1");
        let fp_paused_same = selected_blocked_ticket_fingerprint(Some(&paused_dash), "g1");
        let fp_resumed = selected_blocked_ticket_fingerprint(Some(&resumed_dash), "g1");
        assert_eq!(fp_paused, fp_paused_same);
        assert_ne!(fp_paused, fp_resumed);
    }
}
