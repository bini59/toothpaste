use crate::clarify_card::ClarifyTarget;
use crate::shell::{DesktopShell, ProjectTab};
use crate::theme::TpTheme;
use crate::ui::text_secondary_size;
use gpui_kit::component::{Icon, IconName, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, Point, SharedString, Size, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px, rems,
};
use tp_core::{DashboardState, HtmlArtifactKind, MilestoneData, Run, Ticket, TicketCardContext};

pub const CONTEXT_MENU_MARGIN_PX: f32 = 8.0;
const CONTEXT_MENU_BASE_WIDTH_REMS: f32 = 13.75;
const CONTEXT_MENU_MAX_WIDTH_REMS: f32 = 18.0;
const CONTEXT_MENU_ITEM_HEIGHT_REMS: f32 = 1.95;
const CONTEXT_MENU_SEPARATOR_HEIGHT_REMS: f32 = 0.5625;
const CONTEXT_MENU_VERTICAL_PADDING_REMS: f32 = 0.625;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuIcon {
    Copy,
    Btw,
    ImageView,
    Download,
    ExternalLink,
    Rename,
    Delete,
    Chat,
    Board,
    Milestones,
    Settings,
    Detail,
    Approve,
    Skip,
    Unskip,
    Folder,
    Deploy,
}

impl ContextMenuIcon {
    pub fn to_icon_name(self) -> IconName {
        match self {
            Self::Copy => IconName::Copy,
            Self::Btw => IconName::Bot,
            Self::ImageView => IconName::Maximize,
            Self::Download => IconName::ArrowDown,
            Self::ExternalLink => IconName::ExternalLink,
            Self::Rename => IconName::Settings2,
            Self::Delete => IconName::Delete,
            Self::Chat => IconName::SquareTerminal,
            Self::Board => IconName::LayoutDashboard,
            Self::Milestones => IconName::Network,
            Self::Settings => IconName::Settings,
            Self::Detail => IconName::Info,
            Self::Approve => IconName::Check,
            Self::Skip => IconName::ArrowRight,
            Self::Unskip => IconName::RefreshCw,
            Self::Folder => IconName::Folder,
            Self::Deploy => IconName::ArrowUp,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextInputTarget {
    ChatComposer,
    ChatBtwComposer,
    ChatMemory,
    ChatRename,
    ChatSearch,
    ChatFtsSearch,
    GlobalChatComposer,
    GlobalChatRename,
    BoardReply,
    BoardOverride,
    BlockedReply,
    BlockedSteer,
    BlockedSwitchNote,
    CommandPalette,
    TicketsSearch,
    ProfileUrl,
    ProfileName,
    ClarifyCustom {
        target: ClarifyTarget,
        card_key: String,
        q_idx: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversationMenuTarget {
    ProjectArchive,
    GlobalChat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeBlockMenuContext {
    pub copy_key: Option<String>,
    pub code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextInputContextMenuCapabilities {
    pub editable: bool,
    pub has_selection: bool,
    pub has_text: bool,
    pub masked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketReviewPrInfo {
    pub pr_number: i64,
    pub pr_url: String,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketDetailMenuPayload {
    pub ticket_gid: String,
    pub ticket_key: String,
    pub ticket_name: String,
    pub ticket_url: String,
    pub project_id: Option<String>,
    pub is_blocked: bool,
    pub is_active_run: bool,
    pub review_pr: Option<TicketReviewPrInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseDeployMenuAction {
    All {
        repo: String,
        source: &'static str,
    },
    TicketStaging {
        ticket_gid: String,
        pr_url: String,
        is_preview: bool,
    },
    TicketDirect {
        ticket_gid: String,
        pr_url: String,
    },
    TicketPromote {
        ticket_gid: String,
        pr_url: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuAction {
    CopyText {
        text: String,
        notice: Option<String>,
    },
    OpenUrl {
        url: String,
    },
    CopyCodeBlock {
        copy_key: Option<String>,
        code: String,
    },
    AskBtwFromMessage,
    OpenImageViewer {
        url: String,
    },
    CopyImageToClipboard {
        url: String,
    },
    DownloadAttachment {
        url: String,
        name: String,
    },
    OpenAttachmentExternal {
        url: String,
        name: String,
    },
    OpenArtifactFullView {
        url: String,
        name: String,
        kind: HtmlArtifactKind,
        size: u64,
    },
    OpenArtifactInBrowser {
        url: String,
        name: String,
        kind: HtmlArtifactKind,
        size: u64,
    },
    RenameChatArchive {
        conversation_id: String,
        current_title: String,
    },
    DeleteChatArchive {
        conversation_id: String,
    },
    RenameGlobalChat {
        conversation_id: String,
        current_title: String,
    },
    DeleteGlobalChat {
        conversation_id: String,
    },
    OpenProjectTab {
        project_id: String,
        tab: ProjectTab,
    },
    CopyProjectId {
        project_id: String,
    },
    OpenTicketDetail(Box<TicketDetailMenuPayload>),
    RequestApproveTicket {
        ticket_gid: String,
        ticket_key: String,
    },
    CancelApproveTicket {
        ticket_gid: String,
    },
    SetTicketSkipped {
        ticket_gid: String,
        skip: bool,
    },
    RequestDropTicket {
        ticket_gid: String,
        ticket_key: String,
    },
    PauseTicket {
        ticket_gid: String,
    },
    ResumeTicket {
        ticket_gid: String,
    },
    OpenMilestoneDetail {
        parent_gid: String,
    },
    RequestMilestoneDone {
        parent_gid: String,
    },
    CancelMilestoneDone {
        parent_gid: String,
    },
    RequestReleaseDeploy(ReleaseDeployMenuAction),
    TextInputCut(TextInputTarget),
    TextInputCopy(TextInputTarget),
    TextInputPaste(TextInputTarget),
    TextInputSelectAll(TextInputTarget),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuItem {
    Action {
        id: SharedString,
        label: SharedString,
        icon: Option<ContextMenuIcon>,
        shortcut: Option<SharedString>,
        disabled: bool,
        danger: bool,
        action: ContextMenuAction,
    },
    Separator,
}

impl ContextMenuItem {
    pub fn action(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        icon: Option<ContextMenuIcon>,
        action: ContextMenuAction,
    ) -> Self {
        Self::Action {
            id: id.into(),
            label: label.into(),
            icon,
            shortcut: None,
            disabled: false,
            danger: false,
            action,
        }
    }

    pub fn with_shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        if let Self::Action {
            shortcut: slot, ..
        } = &mut self
        {
            *slot = Some(shortcut.into());
        }
        self
    }

    pub fn with_disabled(mut self, disabled: bool) -> Self {
        if let Self::Action {
            disabled: slot, ..
        } = &mut self
        {
            *slot = disabled;
        }
        self
    }

    pub fn with_danger(mut self, danger: bool) -> Self {
        if let Self::Action { danger: slot, .. } = &mut self {
            *slot = danger;
        }
        self
    }
}

#[derive(Debug, Clone)]
pub struct OpenContextMenu {
    pub anchor: Point<Pixels>,
    pub opened_viewport: Size<Pixels>,
    pub items: Vec<ContextMenuItem>,
}

#[derive(Debug, Clone, Default)]
pub struct ContextMenuState {
    pub open: Option<OpenContextMenu>,
}

impl ContextMenuState {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn open_at(
        &mut self,
        anchor: Point<Pixels>,
        viewport: Size<Pixels>,
        items: Vec<ContextMenuItem>,
    ) {
        if items.is_empty() {
            self.open = None;
            return;
        }
        self.open = Some(OpenContextMenu {
            anchor,
            opened_viewport: viewport,
            items,
        });
    }

    pub fn close(&mut self) -> bool {
        self.open.take().is_some()
    }
}

/// Clamp a popup menu's origin along one axis so it stays within `[margin, viewport - menu - margin]`
/// whenever the viewport is large enough, and falls back safely to `0.0` for tiny viewports.
pub fn clamp_axis(anchor: f32, menu_extent: f32, viewport_extent: f32, margin: f32) -> f32 {
    let viewport = viewport_extent.max(0.0);
    let extent = menu_extent.max(0.0);
    let pad = margin.max(0.0);
    let max_pos = (viewport - extent - pad).max(0.0);
    let min_pos = pad.min(max_pos);
    anchor.clamp(min_pos, max_pos)
}

/// Clamp a popup menu's `(x, y)` origin against the window viewport bounds.
pub fn clamp_menu_position(
    anchor: (f32, f32),
    menu_size: (f32, f32),
    viewport: (f32, f32),
    margin: f32,
) -> (f32, f32) {
    (
        clamp_axis(anchor.0, menu_size.0, viewport.0, margin),
        clamp_axis(anchor.1, menu_size.1, viewport.1, margin),
    )
}

/// Estimate the rendered pixel dimensions `(width, height)` of a context menu for viewport clamping.
pub fn estimate_menu_size(items: &[ContextMenuItem], rem_px: f32) -> (f32, f32) {
    let rem = rem_px.max(10.0);
    let mut height_rems = CONTEXT_MENU_VERTICAL_PADDING_REMS;
    let mut max_width_rems = CONTEXT_MENU_BASE_WIDTH_REMS;

    for item in items {
        match item {
            ContextMenuItem::Separator => {
                height_rems += CONTEXT_MENU_SEPARATOR_HEIGHT_REMS;
            }
            ContextMenuItem::Action {
                label,
                icon,
                shortcut,
                ..
            } => {
                height_rems += CONTEXT_MENU_ITEM_HEIGHT_REMS;
                let label_chars = label.chars().count() as f32;
                let shortcut_chars = shortcut
                    .as_ref()
                    .map(|s| s.chars().count() as f32 + 2.0)
                    .unwrap_or(0.0);
                let icon_extra = if icon.is_some() { 1.6 } else { 0.0 };
                let estimated = 2.6 + icon_extra + label_chars * 0.65 + shortcut_chars * 0.55;
                if estimated > max_width_rems {
                    max_width_rems = estimated;
                }
            }
        }
    }

    let width_rems = max_width_rems.min(CONTEXT_MENU_MAX_WIDTH_REMS);
    (width_rems * rem, height_rems * rem)
}

pub fn build_chat_message_menu_items(
    raw_markdown: &str,
    code_block: Option<CodeBlockMenuContext>,
    allow_btw: bool,
    btw_enabled: bool,
) -> Vec<ContextMenuItem> {
    let mut items = Vec::new();
    if let Some(block) = code_block {
        let code_empty = block.code.is_empty();
        items.push(
            ContextMenuItem::action(
                "ctx-copy-code",
                "코드 복사",
                Some(ContextMenuIcon::Copy),
                ContextMenuAction::CopyCodeBlock {
                    copy_key: block.copy_key,
                    code: block.code,
                },
            )
            .with_disabled(code_empty),
        );
    }

    let markdown_empty = raw_markdown.is_empty();
    items.push(
        ContextMenuItem::action(
            "ctx-copy-message",
            "메시지 전체 복사",
            Some(ContextMenuIcon::Copy),
            ContextMenuAction::CopyText {
                text: raw_markdown.to_string(),
                notice: None,
            },
        )
        .with_disabled(markdown_empty),
    );

    if allow_btw {
        items.push(ContextMenuItem::Separator);
        items.push(
            ContextMenuItem::action(
                "ctx-ask-btw",
                "/btw로 이어서 묻기",
                Some(ContextMenuIcon::Btw),
                ContextMenuAction::AskBtwFromMessage,
            )
            .with_disabled(!btw_enabled),
        );
    }

    items
}

pub fn build_image_attachment_menu_items(
    url: &str,
    name: &str,
    image_ready: bool,
    in_viewer: bool,
) -> Vec<ContextMenuItem> {
    let has_url = !url.trim().is_empty();
    let can_save_or_open = has_url || (in_viewer && image_ready);
    let mut items = Vec::new();
    if !in_viewer {
        items.push(
            ContextMenuItem::action(
                "ctx-img-viewer",
                "이미지 크게 보기",
                Some(ContextMenuIcon::ImageView),
                ContextMenuAction::OpenImageViewer {
                    url: url.to_string(),
                },
            )
            .with_disabled(!image_ready || !has_url),
        );
    }
    items.push(
        ContextMenuItem::action(
            "ctx-img-copy",
            "사진 클립보드 복사",
            Some(ContextMenuIcon::Copy),
            ContextMenuAction::CopyImageToClipboard {
                url: url.to_string(),
            },
        )
        .with_disabled(!image_ready || !has_url),
    );
    items.push(ContextMenuItem::Separator);
    items.push(
        ContextMenuItem::action(
            "ctx-att-download",
            "다운로드",
            Some(ContextMenuIcon::Download),
            ContextMenuAction::DownloadAttachment {
                url: url.to_string(),
                name: name.to_string(),
            },
        )
        .with_disabled(!can_save_or_open),
    );
    items.push(
        ContextMenuItem::action(
            "ctx-att-open-external",
            "외부 브라우저/앱으로 열기",
            Some(ContextMenuIcon::ExternalLink),
            ContextMenuAction::OpenAttachmentExternal {
                url: url.to_string(),
                name: name.to_string(),
            },
        )
        .with_disabled(!can_save_or_open),
    );
    items
}

pub fn build_artifact_attachment_menu_items(
    url: &str,
    name: &str,
    kind: HtmlArtifactKind,
    size: u64,
    svg_image_ready: bool,
) -> Vec<ContextMenuItem> {
    let has_url = !url.trim().is_empty();
    let mut items = vec![
        ContextMenuItem::action(
            "ctx-artifact-open-view",
            if kind == HtmlArtifactKind::Svg {
                "이미지 크게 보기"
            } else {
                "미리보기 열기"
            },
            Some(ContextMenuIcon::ImageView),
            ContextMenuAction::OpenArtifactFullView {
                url: url.to_string(),
                name: name.to_string(),
                kind,
                size,
            },
        )
        .with_disabled(!has_url),
    ];

    if kind == HtmlArtifactKind::Svg {
        items.push(
            ContextMenuItem::action(
                "ctx-svg-copy",
                "사진 클립보드 복사",
                Some(ContextMenuIcon::Copy),
                ContextMenuAction::CopyImageToClipboard {
                    url: url.to_string(),
                },
            )
            .with_disabled(!svg_image_ready || !has_url),
        );
    }

    items.push(ContextMenuItem::Separator);
    items.push(
        ContextMenuItem::action(
            "ctx-artifact-download",
            "다운로드",
            Some(ContextMenuIcon::Download),
            ContextMenuAction::DownloadAttachment {
                url: url.to_string(),
                name: name.to_string(),
            },
        )
        .with_disabled(!has_url),
    );
    items.push(
        ContextMenuItem::action(
            "ctx-artifact-open-external",
            "외부 브라우저/앱으로 열기",
            Some(ContextMenuIcon::ExternalLink),
            ContextMenuAction::OpenArtifactInBrowser {
                url: url.to_string(),
                name: name.to_string(),
                kind,
                size,
            },
        )
        .with_disabled(!has_url),
    );
    items
}

pub fn build_file_attachment_menu_items(url: &str, name: &str) -> Vec<ContextMenuItem> {
    let has_url = !url.trim().is_empty();
    vec![
        ContextMenuItem::action(
            "ctx-file-download",
            "다운로드",
            Some(ContextMenuIcon::Download),
            ContextMenuAction::DownloadAttachment {
                url: url.to_string(),
                name: name.to_string(),
            },
        )
        .with_disabled(!has_url),
        ContextMenuItem::action(
            "ctx-file-open-external",
            "외부 브라우저/앱으로 열기",
            Some(ContextMenuIcon::ExternalLink),
            ContextMenuAction::OpenAttachmentExternal {
                url: url.to_string(),
                name: name.to_string(),
            },
        )
        .with_disabled(!has_url),
    ]
}

pub fn build_conversation_item_menu_items(
    target: ConversationMenuTarget,
    conversation_id: &str,
    current_title: &str,
    busy: bool,
) -> Vec<ContextMenuItem> {
    let (rename_action, delete_action) = match target {
        ConversationMenuTarget::ProjectArchive => (
            ContextMenuAction::RenameChatArchive {
                conversation_id: conversation_id.to_string(),
                current_title: current_title.to_string(),
            },
            ContextMenuAction::DeleteChatArchive {
                conversation_id: conversation_id.to_string(),
            },
        ),
        ConversationMenuTarget::GlobalChat => (
            ContextMenuAction::RenameGlobalChat {
                conversation_id: conversation_id.to_string(),
                current_title: current_title.to_string(),
            },
            ContextMenuAction::DeleteGlobalChat {
                conversation_id: conversation_id.to_string(),
            },
        ),
    };

    vec![
        ContextMenuItem::action(
            "ctx-conv-rename",
            "이름 바꾸기",
            Some(ContextMenuIcon::Rename),
            rename_action,
        )
        .with_disabled(busy),
        ContextMenuItem::Separator,
        ContextMenuItem::action(
            "ctx-conv-delete",
            "삭제",
            Some(ContextMenuIcon::Delete),
            delete_action,
        )
        .with_danger(true)
        .with_disabled(busy),
    ]
}

pub fn build_sidebar_project_menu_items(project_id: &str) -> Vec<ContextMenuItem> {
    vec![
        ContextMenuItem::action(
            "ctx-proj-chat",
            "채팅 열기",
            Some(ContextMenuIcon::Chat),
            ContextMenuAction::OpenProjectTab {
                project_id: project_id.to_string(),
                tab: ProjectTab::Chat,
            },
        ),
        ContextMenuItem::action(
            "ctx-proj-board",
            "보드 열기",
            Some(ContextMenuIcon::Board),
            ContextMenuAction::OpenProjectTab {
                project_id: project_id.to_string(),
                tab: ProjectTab::Board,
            },
        ),
        ContextMenuItem::action(
            "ctx-proj-milestones",
            "마일스톤 열기",
            Some(ContextMenuIcon::Milestones),
            ContextMenuAction::OpenProjectTab {
                project_id: project_id.to_string(),
                tab: ProjectTab::Milestones,
            },
        ),
        ContextMenuItem::action(
            "ctx-proj-settings",
            "프로젝트 설정 열기",
            Some(ContextMenuIcon::Settings),
            ContextMenuAction::OpenProjectTab {
                project_id: project_id.to_string(),
                tab: ProjectTab::Settings,
            },
        ),
        ContextMenuItem::Separator,
        ContextMenuItem::action(
            "ctx-proj-copy-id",
            "프로젝트 ID 복사",
            Some(ContextMenuIcon::Copy),
            ContextMenuAction::CopyProjectId {
                project_id: project_id.to_string(),
            },
        ),
    ]
}

fn issue_source_open_label(url: &str) -> &'static str {
    let lower = url.to_ascii_lowercase();
    if lower.contains("github.com/") {
        "GitHub에서 열기"
    } else if lower.contains("asana.com/") {
        "Asana에서 열기"
    } else if lower.contains("notion.so/") || lower.contains("notion.site/") {
        "Notion에서 열기"
    } else {
        "브라우저에서 열기"
    }
}

pub fn active_worktree_path(run: Option<&Run>) -> Option<String> {
    let run = run?;
    if matches!(run.state.as_deref(), Some("finished") | Some("abandoned")) {
        return None;
    }
    run.worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TicketMenuContext {
    pub ticket_gid: String,
    pub ticket_key: String,
    pub ticket_name: String,
    pub ticket_url: String,
    pub stage: String,
    pub pr_url: Option<String>,
    pub review_pr: Option<TicketReviewPrInfo>,
    pub can_approve: bool,
    pub can_cancel_approve: bool,
    pub can_skip: bool,
    pub can_unskip: bool,
    pub can_drop: bool,
    pub is_blocked: bool,
    pub is_active_run: bool,
    pub is_paused: bool,
    pub can_pause: bool,
    pub can_resume: bool,
    pub worktree_path: Option<String>,
    pub project_id: Option<String>,
    pub busy: bool,
}

impl TicketMenuContext {
    pub fn from_ticket(
        ticket: &Ticket,
        card_ctx: &TicketCardContext,
        project_id: Option<String>,
        busy: bool,
    ) -> Self {
        let pr_url = card_ctx
            .latest_pr
            .as_ref()
            .map(|p| p.url.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let review_pr = card_ctx.latest_pr.as_ref().and_then(|pr| {
            let url = pr.url.trim();
            if url.is_empty() {
                return None;
            }
            let summary = pr
                .latest_review_summary
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let has_review =
                summary.is_some() || pr.head_ai_verdict.is_some() || pr.head_verdict.is_some();
            has_review.then(|| TicketReviewPrInfo {
                pr_number: pr.number,
                pr_url: url.to_string(),
                summary,
            })
        });

        Self {
            ticket_gid: ticket.gid.clone(),
            ticket_key: ticket.key.clone(),
            ticket_name: ticket.name.clone(),
            ticket_url: ticket.url.clone(),
            stage: ticket.stage.clone(),
            pr_url,
            review_pr,
            can_approve: card_ctx.can_approve,
            can_cancel_approve: card_ctx.can_cancel_approve,
            can_skip: card_ctx.can_skip,
            can_unskip: card_ctx.can_unskip,
            can_drop: card_ctx.can_drop,
            is_blocked: card_ctx.is_blocked,
            is_active_run: card_ctx.is_active_run,
            is_paused: card_ctx.is_paused,
            can_pause: card_ctx.can_pause,
            can_resume: card_ctx.can_resume,
            worktree_path: active_worktree_path(card_ctx.latest_run.as_ref()),
            project_id,
            busy,
        }
    }
}

pub fn build_ticket_menu_items(ctx: &TicketMenuContext) -> Vec<ContextMenuItem> {
    let has_key = !ctx.ticket_key.trim().is_empty();
    let has_url = !ctx.ticket_url.trim().is_empty();
    let mut items = vec![
        ContextMenuItem::action(
            "ctx-ticket-detail",
            "상세 열기",
            Some(ContextMenuIcon::Detail),
            ContextMenuAction::OpenTicketDetail(Box::new(TicketDetailMenuPayload {
                ticket_gid: ctx.ticket_gid.clone(),
                ticket_key: ctx.ticket_key.clone(),
                ticket_name: ctx.ticket_name.clone(),
                ticket_url: ctx.ticket_url.clone(),
                project_id: ctx.project_id.clone(),
                is_blocked: ctx.is_blocked,
                is_active_run: ctx.is_active_run,
                review_pr: ctx.review_pr.clone(),
            })),
        ),
        ContextMenuItem::action(
            "ctx-ticket-copy-key",
            "티켓 키 복사",
            Some(ContextMenuIcon::Copy),
            ContextMenuAction::CopyText {
                text: ctx.ticket_key.clone(),
                notice: has_key.then(|| format!("티켓 키 {}를 복사했어요.", ctx.ticket_key)),
            },
        )
        .with_disabled(!has_key),
        ContextMenuItem::action(
            "ctx-ticket-copy-url",
            "이슈 URL 복사",
            Some(ContextMenuIcon::Copy),
            ContextMenuAction::CopyText {
                text: ctx.ticket_url.clone(),
                notice: Some("이슈 URL을 복사했어요.".to_string()),
            },
        )
        .with_disabled(!has_url),
    ];

    if let Some(pr_url) = ctx
        .pr_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        items.push(ContextMenuItem::action(
            "ctx-ticket-copy-pr-url",
            "연결된 PR URL 복사",
            Some(ContextMenuIcon::Copy),
            ContextMenuAction::CopyText {
                text: pr_url.to_string(),
                notice: Some("PR URL을 복사했어요.".to_string()),
            },
        ));
    }

    items.push(
        ContextMenuItem::action(
            "ctx-ticket-open-browser",
            issue_source_open_label(&ctx.ticket_url),
            Some(ContextMenuIcon::ExternalLink),
            ContextMenuAction::OpenUrl {
                url: ctx.ticket_url.clone(),
            },
        )
        .with_disabled(!has_url),
    );

    // Status actions
    let mut status_items = Vec::new();
    if ctx.can_cancel_approve {
        status_items.push(
            ContextMenuItem::action(
                "ctx-ticket-approve-cancel",
                "승인 취소",
                Some(ContextMenuIcon::Unskip),
                ContextMenuAction::CancelApproveTicket {
                    ticket_gid: ctx.ticket_gid.clone(),
                },
            )
            .with_disabled(ctx.busy),
        );
    } else if ctx.stage == "reviewed" {
        status_items.push(
            ContextMenuItem::action(
                "ctx-ticket-approve",
                "승인",
                Some(ContextMenuIcon::Approve),
                ContextMenuAction::RequestApproveTicket {
                    ticket_gid: ctx.ticket_gid.clone(),
                    ticket_key: ctx.ticket_key.clone(),
                },
            )
            .with_disabled(ctx.busy || !ctx.can_approve),
        );
    }

    if ctx.can_unskip {
        status_items.push(
            ContextMenuItem::action(
                "ctx-ticket-unskip",
                "복원",
                Some(ContextMenuIcon::Unskip),
                ContextMenuAction::SetTicketSkipped {
                    ticket_gid: ctx.ticket_gid.clone(),
                    skip: false,
                },
            )
            .with_disabled(ctx.busy),
        );
    } else if ctx.can_skip {
        status_items.push(
            ContextMenuItem::action(
                "ctx-ticket-skip",
                "건너뛰기",
                Some(ContextMenuIcon::Skip),
                ContextMenuAction::SetTicketSkipped {
                    ticket_gid: ctx.ticket_gid.clone(),
                    skip: true,
                },
            )
            .with_disabled(ctx.busy),
        );
    }

    if ctx.can_resume {
        status_items.push(
            ContextMenuItem::action(
                "ctx-ticket-resume",
                "이어서 실행",
                Some(ContextMenuIcon::Unskip),
                ContextMenuAction::ResumeTicket {
                    ticket_gid: ctx.ticket_gid.clone(),
                },
            )
            .with_disabled(ctx.busy),
        );
    }

    if ctx.can_pause {
        status_items.push(
            ContextMenuItem::action(
                "ctx-ticket-pause",
                "일시정지",
                Some(ContextMenuIcon::Detail),
                ContextMenuAction::PauseTicket {
                    ticket_gid: ctx.ticket_gid.clone(),
                },
            )
            .with_disabled(ctx.busy),
        );
    }

    if ctx.can_drop {
        status_items.push(
            ContextMenuItem::action(
                "ctx-ticket-drop",
                "드롭",
                Some(ContextMenuIcon::Delete),
                ContextMenuAction::RequestDropTicket {
                    ticket_gid: ctx.ticket_gid.clone(),
                    ticket_key: ctx.ticket_key.clone(),
                },
            )
            .with_danger(true)
            .with_disabled(ctx.busy),
        );
    }

    if !status_items.is_empty() {
        items.push(ContextMenuItem::Separator);
        items.extend(status_items);
    }

    // Dev support actions
    let mut dev_items = Vec::new();
    if let Some(wt_path) = ctx
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        dev_items.push(ContextMenuItem::action(
            "ctx-ticket-copy-worktree",
            "워크트리 경로 복사",
            Some(ContextMenuIcon::Folder),
            ContextMenuAction::CopyText {
                text: wt_path.to_string(),
                notice: Some("워크트리 경로를 복사했어요.".to_string()),
            },
        ));
    }
    if let Some(pid) = ctx
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        dev_items.push(ContextMenuItem::action(
            "ctx-ticket-open-chat",
            "소속 프로젝트 채팅 열기",
            Some(ContextMenuIcon::Chat),
            ContextMenuAction::OpenProjectTab {
                project_id: pid.to_string(),
                tab: ProjectTab::Chat,
            },
        ));
    }
    if !dev_items.is_empty() {
        items.push(ContextMenuItem::Separator);
        items.extend(dev_items);
    }

    items
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MilestoneMenuContext {
    pub parent_gid: String,
    pub branch: String,
    pub issue_url: Option<String>,
    pub pr_links: Vec<(Option<String>, Option<i64>, String)>,
    pub has_open_ms: bool,
    pub is_done: bool,
    pub busy_subtasks_count: usize,
    pub action_busy: bool,
    pub in_detail: bool,
}

impl MilestoneMenuContext {
    pub fn from_milestone(
        milestone: &MilestoneData,
        dashboard: &DashboardState,
        action_busy: bool,
        in_detail: bool,
    ) -> Self {
        let mut pr_links = Vec::new();
        for ms_ticket in &milestone.ms {
            if let Some(pr) = dashboard
                .prs
                .iter()
                .filter(|p| p.ticket_gid == ms_ticket.gid && !p.url.trim().is_empty())
                .max_by_key(|p| p.number)
            {
                let url = pr.url.trim().to_string();
                if !pr_links.iter().any(|(_, _, existing)| existing == &url) {
                    let repo = (!pr.repo.trim().is_empty()).then(|| pr.repo.trim().to_string());
                    pr_links.push((repo, Some(pr.number), url));
                }
            }
        }
        Self {
            parent_gid: milestone.gid.clone(),
            branch: milestone.branch.clone(),
            issue_url: milestone
                .url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            pr_links,
            has_open_ms: milestone.has_open_ms,
            is_done: milestone.done_at.is_some(),
            busy_subtasks_count: milestone.busy_subtasks_count,
            action_busy,
            in_detail,
        }
    }
}

pub fn build_milestone_menu_items(ctx: &MilestoneMenuContext) -> Vec<ContextMenuItem> {
    let mut items = Vec::new();

    if !ctx.in_detail {
        items.push(ContextMenuItem::action(
            "ctx-ms-open-detail",
            "마일스톤 열기",
            Some(ContextMenuIcon::Milestones),
            ContextMenuAction::OpenMilestoneDetail {
                parent_gid: ctx.parent_gid.clone(),
            },
        ));
    }

    if ctx.has_open_ms {
        if !items.is_empty() {
            items.push(ContextMenuItem::Separator);
        }
        if ctx.is_done {
            items.push(
                ContextMenuItem::action(
                    "ctx-ms-done-cancel",
                    "마일스톤 완료 취소",
                    Some(ContextMenuIcon::Unskip),
                    ContextMenuAction::CancelMilestoneDone {
                        parent_gid: ctx.parent_gid.clone(),
                    },
                )
                .with_disabled(ctx.action_busy),
            );
        } else {
            items.push(
                ContextMenuItem::action(
                    "ctx-ms-done",
                    "마일스톤 작업 완료",
                    Some(ContextMenuIcon::Approve),
                    ContextMenuAction::RequestMilestoneDone {
                        parent_gid: ctx.parent_gid.clone(),
                    },
                )
                .with_disabled(ctx.action_busy || ctx.busy_subtasks_count > 0),
            );
        }
    }

    if !items.is_empty() {
        items.push(ContextMenuItem::Separator);
    }

    let issue_url = ctx
        .issue_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    items.push(
        ContextMenuItem::action(
            "ctx-ms-open-issue",
            "마일스톤 이슈 브라우저에서 열기",
            Some(ContextMenuIcon::ExternalLink),
            ContextMenuAction::OpenUrl {
                url: issue_url.unwrap_or_default().to_string(),
            },
        )
        .with_disabled(issue_url.is_none()),
    );

    let multi_pr = ctx.pr_links.len() > 1;
    for (idx, (repo, pr_num, pr_url)) in ctx.pr_links.iter().enumerate() {
        let trimmed = pr_url.trim();
        if trimmed.is_empty() {
            continue;
        }
        let repo_suffix = if multi_pr {
            repo.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|r| format!(" ({r})"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let label = match pr_num {
            Some(num) => format!("마일스톤 PR #{num}{repo_suffix} 브라우저에서 열기"),
            None => format!("마일스톤 PR{repo_suffix} 브라우저에서 열기"),
        };
        items.push(ContextMenuItem::action(
            format!("ctx-ms-open-pr-{idx}"),
            label,
            Some(ContextMenuIcon::ExternalLink),
            ContextMenuAction::OpenUrl {
                url: trimmed.to_string(),
            },
        ));
    }

    items.push(ContextMenuItem::Separator);
    let branch_trimmed = ctx.branch.trim();
    items.push(
        ContextMenuItem::action(
            "ctx-ms-copy-branch",
            "마일스톤 브랜치명 복사",
            Some(ContextMenuIcon::Copy),
            ContextMenuAction::CopyText {
                text: branch_trimmed.to_string(),
                notice: (!branch_trimmed.is_empty())
                    .then(|| format!("브랜치명 {branch_trimmed}를 복사했어요.")),
            },
        )
        .with_disabled(branch_trimmed.is_empty()),
    );

    items
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReleaseRowMenuContext {
    pub deploy_actions: Vec<ReleaseDeployMenuAction>,
    pub deploy_busy: bool,
    pub diff_url: Option<String>,
    pub pr_url: Option<String>,
    pub pr_label: Option<String>,
    pub commit_url: Option<String>,
    pub commit_sha: Option<String>,
}

pub fn build_release_row_menu_items(ctx: &ReleaseRowMenuContext) -> Vec<ContextMenuItem> {
    let mut items = Vec::new();

    for (idx, action) in ctx.deploy_actions.iter().enumerate() {
        let label = match action {
            ReleaseDeployMenuAction::All { .. } => "staging 전체 → prod 배포 요청",
            ReleaseDeployMenuAction::TicketStaging {
                is_preview: false, ..
            } => "staging 머지 배포 요청",
            ReleaseDeployMenuAction::TicketStaging {
                is_preview: true, ..
            } => "프리뷰 배포 요청",
            ReleaseDeployMenuAction::TicketDirect { .. } => "prod 직행 배포 요청",
            ReleaseDeployMenuAction::TicketPromote { .. } => "prod 반영 배포 요청",
        };
        items.push(
            ContextMenuItem::action(
                format!("ctx-rel-deploy-{idx}"),
                label,
                Some(ContextMenuIcon::Deploy),
                ContextMenuAction::RequestReleaseDeploy(action.clone()),
            )
            .with_disabled(ctx.deploy_busy),
        );
    }

    let mut link_items = Vec::new();
    if let Some(diff_url) = ctx
        .diff_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        link_items.push(ContextMenuItem::action(
            "ctx-rel-open-diff",
            "staging diff 브라우저에서 열기",
            Some(ContextMenuIcon::ExternalLink),
            ContextMenuAction::OpenUrl {
                url: diff_url.to_string(),
            },
        ));
    }
    if let Some(pr_url) = ctx
        .pr_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let label = ctx
            .pr_label
            .clone()
            .unwrap_or_else(|| "PR 브라우저에서 열기".to_string());
        link_items.push(ContextMenuItem::action(
            "ctx-rel-open-pr",
            label,
            Some(ContextMenuIcon::ExternalLink),
            ContextMenuAction::OpenUrl {
                url: pr_url.to_string(),
            },
        ));
    }
    if let Some(commit_url) = ctx
        .commit_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        link_items.push(ContextMenuItem::action(
            "ctx-rel-open-commit",
            "커밋 브라우저에서 열기",
            Some(ContextMenuIcon::ExternalLink),
            ContextMenuAction::OpenUrl {
                url: commit_url.to_string(),
            },
        ));
    }

    if !link_items.is_empty() {
        if !items.is_empty() {
            items.push(ContextMenuItem::Separator);
        }
        items.extend(link_items);
    }

    if !items.is_empty() {
        items.push(ContextMenuItem::Separator);
    }

    let sha = ctx
        .commit_sha
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let short_sha: String = sha
        .map(|s| s.chars().take(7).collect())
        .unwrap_or_default();
    items.push(
        ContextMenuItem::action(
            "ctx-rel-copy-sha",
            "커밋 SHA 복사",
            Some(ContextMenuIcon::Copy),
            ContextMenuAction::CopyText {
                text: sha.unwrap_or_default().to_string(),
                notice: sha.map(|_| format!("커밋 SHA {short_sha}를 복사했어요.")),
            },
        )
        .with_disabled(sha.is_none()),
    );

    items
}

pub fn build_text_input_menu_items(
    caps: TextInputContextMenuCapabilities,
    target: TextInputTarget,
    is_macos: bool,
) -> Vec<ContextMenuItem> {
    let (cut_key, copy_key, paste_key, select_all_key) = if is_macos {
        ("⌘X", "⌘C", "⌘V", "⌘A")
    } else {
        ("Ctrl+X", "Ctrl+C", "Ctrl+V", "Ctrl+A")
    };
    let can_copy = caps.has_selection && !caps.masked;
    let can_cut = caps.editable && can_copy;

    vec![
        ContextMenuItem::action(
            "ctx-input-cut",
            "잘라내기",
            None,
            ContextMenuAction::TextInputCut(target.clone()),
        )
        .with_shortcut(cut_key)
        .with_disabled(!can_cut),
        ContextMenuItem::action(
            "ctx-input-copy",
            "복사",
            None,
            ContextMenuAction::TextInputCopy(target.clone()),
        )
        .with_shortcut(copy_key)
        .with_disabled(!can_copy),
        ContextMenuItem::action(
            "ctx-input-paste",
            "붙여넣기",
            None,
            ContextMenuAction::TextInputPaste(target.clone()),
        )
        .with_shortcut(paste_key)
        .with_disabled(!caps.editable),
        ContextMenuItem::Separator,
        ContextMenuItem::action(
            "ctx-input-select-all",
            "모두 선택",
            None,
            ContextMenuAction::TextInputSelectAll(target),
        )
        .with_shortcut(select_all_key)
        .with_disabled(!caps.has_text),
    ]
}

/// Wrap an input/textarea element in a transparent container that opens the shared
/// text-editing context menu on right-click.
pub fn with_text_input_context_menu(
    target: TextInputTarget,
    child: impl IntoElement,
    cx: &mut Context<DesktopShell>,
) -> gpui_kit::Div {
    div()
        .w_full()
        .min_w_0()
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                this.open_text_input_context_menu(target.clone(), ev.position, window, cx);
                cx.stop_propagation();
            }),
        )
        .child(child)
}

pub fn render_context_menu_overlay(
    menu: &OpenContextMenu,
    window: &Window,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let rem_px: f32 = window.rem_size().into();
    let viewport = window.viewport_size();
    let viewport_w: f32 = viewport.width.into();
    let viewport_h: f32 = viewport.height.into();
    let anchor_x: f32 = menu.anchor.x.into();
    let anchor_y: f32 = menu.anchor.y.into();

    let (menu_w, menu_h) = estimate_menu_size(&menu.items, rem_px);
    let (clamped_x, clamped_y) = clamp_menu_position(
        (anchor_x, anchor_y),
        (menu_w, menu_h),
        (viewport_w, viewport_h),
        CONTEXT_MENU_MARGIN_PX,
    );

    let has_any_icon = menu.items.iter().any(|item| {
        matches!(
            item,
            ContextMenuItem::Action {
                icon: Some(_),
                ..
            }
        )
    });

    let danger_fg = if palette.is_dark {
        palette.danger.s500
    } else {
        palette.danger.s600
    };

    let mut card = v_flex()
        .id("tp-context-menu-card")
        .absolute()
        .left(px(clamped_x))
        .top(px(clamped_y))
        .w(px(menu_w))
        .max_w(px((viewport_w - CONTEXT_MENU_MARGIN_PX * 2.0).max(120.0)))
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .shadow_xl()
        .p_1()
        .gap_0p5()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Right, |_, _, cx| {
            cx.stop_propagation();
        });

    for (idx, item) in menu.items.iter().enumerate() {
        match item {
            ContextMenuItem::Separator => {
                card = card.child(div().w_full().h(px(1.0)).my_1().bg(palette.border));
            }
            ContextMenuItem::Action {
                id,
                label,
                icon,
                shortcut,
                disabled,
                danger,
                action,
            } => {
                let disabled = *disabled;
                let danger = *danger;
                let action_clone = action.clone();
                let fg_color = if disabled {
                    palette.text_muted
                } else if danger {
                    danger_fg
                } else {
                    palette.text_main
                };
                let icon_color = if disabled {
                    palette.text_muted
                } else if danger {
                    danger_fg
                } else {
                    palette.text_muted
                };
                let hover_bg = if danger {
                    palette.danger.s50
                } else {
                    palette.grey.s100
                };

                card = card.child(
                    h_flex()
                        .id((id.clone(), idx))
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .rounded_md()
                        .px_2p5()
                        .py_1p5()
                        .text_size(text_secondary_size())
                        .text_color(fg_color)
                        .when(disabled, |row| row.opacity(0.45))
                        .when(!disabled, |row| {
                            row.cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.close_context_menu(cx);
                                    this.execute_context_menu_action(
                                        action_clone.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                        })
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap_2()
                                .when(has_any_icon, |inner| {
                                    inner.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .flex_shrink_0()
                                            .w(rems(0.95))
                                            .text_color(icon_color)
                                            .when_some(*icon, |slot, ic| {
                                                slot.child(
                                                    Icon::new(ic.to_icon_name()).size(rems(0.9)),
                                                )
                                            }),
                                    )
                                })
                                .child(div().flex_1().min_w_0().truncate().child(label.clone())),
                        )
                        .when_some(shortcut.clone(), |row, key| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(rems(0.72))
                                    .text_color(palette.text_muted)
                                    .child(key),
                            )
                        }),
                );
            }
        }
    }

    div()
        .id("tp-context-menu-backdrop")
        .absolute()
        .inset_0()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.close_context_menu(cx);
                cx.stop_propagation();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, _, _, cx| {
                this.close_context_menu(cx);
                cx.stop_propagation();
            }),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(|this, _, _, cx| {
                this.close_context_menu(cx);
                cx.stop_propagation();
            }),
        )
        .child(card)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action_labels(items: &[ContextMenuItem]) -> Vec<&str> {
        items
            .iter()
            .filter_map(|item| match item {
                ContextMenuItem::Action { label, .. } => Some(label.as_ref()),
                ContextMenuItem::Separator => None,
            })
            .collect()
    }

    #[test]
    fn clamp_menu_position_keeps_interior_and_clamps_right_bottom_and_tiny_viewports() {
        // Interior position stays unchanged.
        assert_eq!(
            clamp_menu_position((300.0, 200.0), (220.0, 160.0), (1280.0, 820.0), 8.0),
            (300.0, 200.0)
        );

        // Right & bottom edges clamp inside viewport with margin.
        let (x, y) = clamp_menu_position((1220.0, 780.0), (220.0, 160.0), (1280.0, 820.0), 8.0);
        assert_eq!((x, y), (1052.0, 652.0));
        assert!(x + 220.0 <= 1280.0 - 8.0);
        assert!(y + 160.0 <= 820.0 - 8.0);

        // Top-left & negative coordinates clamp to margin.
        assert_eq!(
            clamp_menu_position((-12.0, 2.0), (220.0, 160.0), (1280.0, 820.0), 8.0),
            (8.0, 8.0)
        );

        // Tiny viewport smaller than menu safely clamps to 0.0 without panicking.
        assert_eq!(
            clamp_menu_position((100.0, 90.0), (240.0, 200.0), (160.0, 120.0), 8.0),
            (0.0, 0.0)
        );
    }

    #[test]
    fn estimate_menu_size_grows_with_items_separators_and_scale() {
        let small = build_file_attachment_menu_items("/a", "a.txt");
        let large = build_sidebar_project_menu_items("proj-1");

        let (w_small, h_small) = estimate_menu_size(&small, 16.0);
        let (w_large, h_large) = estimate_menu_size(&large, 16.0);
        let (w_scaled, h_scaled) = estimate_menu_size(&large, 20.0);

        assert!(w_small > 0.0 && h_small > 0.0);
        assert!(h_large > h_small);
        assert!(w_scaled > w_large);
        assert!(h_scaled > h_large);
    }

    #[test]
    fn chat_message_menu_builder_covers_project_assistant_code_block_and_global() {
        // Project chat assistant message with code block
        let items = build_chat_message_menu_items(
            "```rust\nfn main() {}\n```",
            Some(CodeBlockMenuContext {
                copy_key: Some("conv-1:chat-msg-0".to_string()),
                code: "fn main() {}".to_string(),
            }),
            true,
            true,
        );
        assert_eq!(
            action_labels(&items),
            vec!["코드 복사", "메시지 전체 복사", "/btw로 이어서 묻기"]
        );
        assert!(matches!(items[2], ContextMenuItem::Separator));
        assert!(matches!(
            &items[0],
            ContextMenuItem::Action {
                disabled: false,
                action: ContextMenuAction::CopyCodeBlock { code, .. },
                ..
            } if code == "fn main() {}"
        ));

        // Global chat / user message omits /btw and disables copy on empty text
        let empty_global = build_chat_message_menu_items("", None, false, false);
        assert_eq!(action_labels(&empty_global), vec!["메시지 전체 복사"]);
        assert!(matches!(
            &empty_global[0],
            ContextMenuItem::Action { disabled: true, .. }
        ));

        // Project assistant when btw is unavailable disables /btw item
        let disabled_btw = build_chat_message_menu_items("hello", None, true, false);
        assert_eq!(
            action_labels(&disabled_btw),
            vec!["메시지 전체 복사", "/btw로 이어서 묻기"]
        );
        assert!(matches!(
            disabled_btw.last(),
            Some(ContextMenuItem::Action { disabled: true, .. })
        ));
    }

    #[test]
    fn attachment_menu_builders_respect_ready_viewer_and_artifact_kind() {
        // Image thumbnail before load disables viewer & clipboard copy
        let loading_img = build_image_attachment_menu_items("/img.png", "img.png", false, false);
        assert_eq!(
            action_labels(&loading_img),
            vec![
                "이미지 크게 보기",
                "사진 클립보드 복사",
                "다운로드",
                "외부 브라우저/앱으로 열기",
            ]
        );
        assert!(matches!(
            &loading_img[0],
            ContextMenuItem::Action { disabled: true, .. }
        ));
        assert!(matches!(
            &loading_img[1],
            ContextMenuItem::Action { disabled: true, .. }
        ));

        // Inside image viewer omits "이미지 크게 보기" and enables copy
        let in_viewer = build_image_attachment_menu_items("/img.png", "img.png", true, true);
        assert_eq!(
            action_labels(&in_viewer),
            vec!["사진 클립보드 복사", "다운로드", "외부 브라우저/앱으로 열기"]
        );
        assert!(matches!(
            &in_viewer[0],
            ContextMenuItem::Action { disabled: false, .. }
        ));

        // SVG artifact includes image copy; HTML artifact does not
        let svg_items = build_artifact_attachment_menu_items(
            "/chart.svg",
            "chart.svg",
            HtmlArtifactKind::Svg,
            512,
            true,
        );
        assert_eq!(
            action_labels(&svg_items),
            vec![
                "이미지 크게 보기",
                "사진 클립보드 복사",
                "다운로드",
                "외부 브라우저/앱으로 열기",
            ]
        );
        let html_items = build_artifact_attachment_menu_items(
            "/demo.html",
            "demo.html",
            HtmlArtifactKind::Html,
            1024,
            false,
        );
        assert_eq!(
            action_labels(&html_items),
            vec!["미리보기 열기", "다운로드", "외부 브라우저/앱으로 열기"]
        );

        // Empty URL disables URL-backed actions
        let empty_file = build_file_attachment_menu_items("   ", "broken.txt");
        for item in &empty_file {
            if let ContextMenuItem::Action { disabled, .. } = item {
                assert!(disabled);
            }
        }
        let empty_img = build_image_attachment_menu_items("", "broken.png", false, false);
        for item in &empty_img {
            if let ContextMenuItem::Action { disabled, .. } = item {
                assert!(disabled);
            }
        }
    }

    #[test]
    fn conversation_and_sidebar_project_menu_builders_produce_expected_items() {
        let archive_items = build_conversation_item_menu_items(
            ConversationMenuTarget::ProjectArchive,
            "conv-1",
            "이전 대화",
            false,
        );
        assert_eq!(action_labels(&archive_items), vec!["이름 바꾸기", "삭제"]);
        assert!(matches!(
            archive_items.last(),
            Some(ContextMenuItem::Action {
                danger: true,
                disabled: false,
                action: ContextMenuAction::DeleteChatArchive { conversation_id },
                ..
            }) if conversation_id == "conv-1"
        ));

        let global_busy = build_conversation_item_menu_items(
            ConversationMenuTarget::GlobalChat,
            "gc-9",
            "전역 대화",
            true,
        );
        assert!(matches!(
            &global_busy[0],
            ContextMenuItem::Action {
                disabled: true,
                action: ContextMenuAction::RenameGlobalChat { conversation_id, .. },
                ..
            } if conversation_id == "gc-9"
        ));
        assert!(matches!(
            global_busy.last(),
            Some(ContextMenuItem::Action {
                danger: true,
                disabled: true,
                action: ContextMenuAction::DeleteGlobalChat { conversation_id },
                ..
            }) if conversation_id == "gc-9"
        ));

        let sidebar_items = build_sidebar_project_menu_items("proj-alpha");
        assert_eq!(
            action_labels(&sidebar_items),
            vec![
                "채팅 열기",
                "보드 열기",
                "마일스톤 열기",
                "프로젝트 설정 열기",
                "프로젝트 ID 복사",
            ]
        );
        assert!(matches!(sidebar_items[4], ContextMenuItem::Separator));
        assert!(matches!(
            sidebar_items.last(),
            Some(ContextMenuItem::Action {
                action: ContextMenuAction::CopyProjectId { project_id },
                ..
            }) if project_id == "proj-alpha"
        ));
    }

    #[test]
    fn text_input_menu_builder_respects_capabilities_and_platform_shortcuts() {
        let editable_selected = build_text_input_menu_items(
            TextInputContextMenuCapabilities {
                editable: true,
                has_selection: true,
                has_text: true,
                masked: false,
            },
            TextInputTarget::ChatComposer,
            true,
        );
        assert_eq!(
            action_labels(&editable_selected),
            vec!["잘라내기", "복사", "붙여넣기", "모두 선택"]
        );
        let shortcuts: Vec<Option<&str>> = editable_selected
            .iter()
            .filter_map(|item| match item {
                ContextMenuItem::Action { shortcut, .. } => Some(shortcut.as_deref()),
                ContextMenuItem::Separator => None,
            })
            .collect();
        assert_eq!(
            shortcuts,
            vec![Some("⌘X"), Some("⌘C"), Some("⌘V"), Some("⌘A")]
        );
        for item in &editable_selected {
            if let ContextMenuItem::Action { disabled, .. } = item {
                assert!(!disabled);
            }
        }

        // Readonly empty input on non-macOS disables cut/copy/paste/select-all and uses Ctrl+*
        let readonly_empty = build_text_input_menu_items(
            TextInputContextMenuCapabilities {
                editable: false,
                has_selection: false,
                has_text: false,
                masked: false,
            },
            TextInputTarget::GlobalChatComposer,
            false,
        );
        let non_mac_shortcuts: Vec<Option<&str>> = readonly_empty
            .iter()
            .filter_map(|item| match item {
                ContextMenuItem::Action { shortcut, .. } => Some(shortcut.as_deref()),
                ContextMenuItem::Separator => None,
            })
            .collect();
        assert_eq!(
            non_mac_shortcuts,
            vec![Some("Ctrl+X"), Some("Ctrl+C"), Some("Ctrl+V"), Some("Ctrl+A")]
        );
        for item in &readonly_empty {
            if let ContextMenuItem::Action { disabled, .. } = item {
                assert!(disabled);
            }
        }

        // Editable without selection enables paste & select-all, disables cut & copy
        let no_sel = build_text_input_menu_items(
            TextInputContextMenuCapabilities {
                editable: true,
                has_selection: false,
                has_text: true,
                masked: false,
            },
            TextInputTarget::ChatComposer,
            true,
        );
        assert!(matches!(
            &no_sel[0],
            ContextMenuItem::Action { disabled: true, .. }
        ));
        assert!(matches!(
            &no_sel[1],
            ContextMenuItem::Action { disabled: true, .. }
        ));
        assert!(matches!(
            &no_sel[2],
            ContextMenuItem::Action { disabled: false, .. }
        ));
        assert!(matches!(
            &no_sel[4],
            ContextMenuItem::Action { disabled: false, .. }
        ));
    }

    #[test]
    fn context_menu_state_opens_closes_and_ignores_empty_items() {
        let mut state = ContextMenuState::default();
        assert!(!state.is_open());
        assert!(!state.close());

        state.open_at(
            gpui_kit::point(px(10.0), px(20.0)),
            gpui_kit::size(px(1280.0), px(820.0)),
            Vec::new(),
        );
        assert!(!state.is_open());

        state.open_at(
            gpui_kit::point(px(10.0), px(20.0)),
            gpui_kit::size(px(1280.0), px(820.0)),
            build_sidebar_project_menu_items("p1"),
        );
        assert!(state.is_open());
        assert!(state.close());
        assert!(!state.is_open());
    }

    fn find_action<'a>(
        items: &'a [ContextMenuItem],
        target_label: &str,
    ) -> Option<(bool, bool, &'a ContextMenuAction)> {
        items.iter().find_map(|item| match item {
            ContextMenuItem::Action {
                label,
                disabled,
                danger,
                action,
                ..
            } if label.as_ref() == target_label => Some((*disabled, *danger, action)),
            _ => None,
        })
    }

    #[test]
    fn ticket_menu_builder_handles_reviewed_approve_pr_worktree_and_sources() {
        let reviewed = TicketMenuContext {
            ticket_gid: "t-1".to_string(),
            ticket_key: "APP-638".to_string(),
            ticket_name: "컨텍스트 메뉴".to_string(),
            ticket_url: "https://github.com/acme/app/issues/638".to_string(),
            stage: "reviewed".to_string(),
            pr_url: Some("https://github.com/acme/app/pull/700".to_string()),
            review_pr: Some(TicketReviewPrInfo {
                pr_number: 700,
                pr_url: "https://github.com/acme/app/pull/700".to_string(),
                summary: Some("LGTM".to_string()),
            }),
            can_approve: true,
            can_cancel_approve: false,
            can_skip: false,
            can_unskip: false,
            can_drop: true,
            is_blocked: false,
            worktree_path: Some("/tmp/worktrees/app/638".to_string()),
            project_id: Some("proj-app".to_string()),
            busy: false,
            ..Default::default()
        };
        let items = build_ticket_menu_items(&reviewed);
        assert_eq!(
            action_labels(&items),
            vec![
                "상세 열기",
                "티켓 키 복사",
                "이슈 URL 복사",
                "연결된 PR URL 복사",
                "GitHub에서 열기",
                "승인",
                "드롭",
                "워크트리 경로 복사",
                "소속 프로젝트 채팅 열기",
            ]
        );
        let (approve_disabled, _, approve_action) = find_action(&items, "승인").unwrap();
        assert!(!approve_disabled);
        assert!(matches!(
            approve_action,
            ContextMenuAction::RequestApproveTicket { ticket_gid, .. } if ticket_gid == "t-1"
        ));
        let (drop_disabled, drop_danger, _) = find_action(&items, "드롭").unwrap();
        assert!(!drop_disabled);
        assert!(drop_danger);

        // Reviewed stage with can_approve == false keeps Approve visible but disabled
        let blocked_approve = TicketMenuContext {
            can_approve: false,
            ticket_url: "https://app.asana.com/0/123/456".to_string(),
            ..reviewed.clone()
        };
        let blocked_items = build_ticket_menu_items(&blocked_approve);
        assert!(find_action(&blocked_items, "Asana에서 열기").is_some());
        let (disabled, _, _) = find_action(&blocked_items, "승인").unwrap();
        assert!(disabled);

        // Approving stage swaps Approve for Cancel Approve
        let approving = TicketMenuContext {
            stage: "approving".to_string(),
            can_approve: false,
            can_cancel_approve: true,
            ..reviewed
        };
        let approving_items = build_ticket_menu_items(&approving);
        assert!(find_action(&approving_items, "승인").is_none());
        let (cancel_disabled, _, cancel_action) = find_action(&approving_items, "승인 취소").unwrap();
        assert!(!cancel_disabled);
        assert!(matches!(
            cancel_action,
            ContextMenuAction::CancelApproveTicket { ticket_gid } if ticket_gid == "t-1"
        ));
    }

    #[test]
    fn ticket_menu_builder_toggles_skip_unskip_and_omits_optional_dev_items() {
        let queued = TicketMenuContext {
            ticket_gid: "t-2".to_string(),
            ticket_key: "TP-2".to_string(),
            ticket_name: "대기 티켓".to_string(),
            ticket_url: "https://www.notion.so/workspace/page-123".to_string(),
            stage: "queued".to_string(),
            pr_url: None,
            review_pr: None,
            can_approve: false,
            can_cancel_approve: false,
            can_skip: true,
            can_unskip: false,
            can_drop: false,
            is_blocked: false,
            worktree_path: None,
            project_id: None,
            busy: false,
            ..Default::default()
        };
        let queued_items = build_ticket_menu_items(&queued);
        assert_eq!(
            action_labels(&queued_items),
            vec![
                "상세 열기",
                "티켓 키 복사",
                "이슈 URL 복사",
                "Notion에서 열기",
                "건너뛰기",
            ]
        );
        let (skip_disabled, _, skip_action) = find_action(&queued_items, "건너뛰기").unwrap();
        assert!(!skip_disabled);
        assert!(matches!(
            skip_action,
            ContextMenuAction::SetTicketSkipped {
                ticket_gid,
                skip: true
            } if ticket_gid == "t-2"
        ));

        // Skipped ticket shows Unskip ("복원") and respects busy flag
        let skipped_busy = TicketMenuContext {
            stage: "skipped".to_string(),
            can_skip: false,
            can_unskip: true,
            busy: true,
            ..queued
        };
        let skipped_items = build_ticket_menu_items(&skipped_busy);
        assert!(find_action(&skipped_items, "건너뛰기").is_none());
        let (unskip_disabled, _, unskip_action) = find_action(&skipped_items, "복원").unwrap();
        assert!(unskip_disabled);
        assert!(matches!(
            unskip_action,
            ContextMenuAction::SetTicketSkipped {
                ticket_gid,
                skip: false
            } if ticket_gid == "t-2"
        ));

        // Active vs finished/abandoned run worktree path extraction
        let active_run = Run {
            worktree_path: Some("/tmp/wt-active".to_string()),
            state: Some("active".to_string()),
            ..Default::default()
        };
        assert_eq!(
            active_worktree_path(Some(&active_run)).as_deref(),
            Some("/tmp/wt-active")
        );
        let finished_run = Run {
            worktree_path: Some("/tmp/wt-done".to_string()),
            state: Some("finished".to_string()),
            ..Default::default()
        };
        assert_eq!(active_worktree_path(Some(&finished_run)), None);
        let abandoned_run = Run {
            worktree_path: Some("/tmp/wt-abandoned".to_string()),
            state: Some("abandoned".to_string()),
            ..Default::default()
        };
        assert_eq!(active_worktree_path(Some(&abandoned_run)), None);
    }

    #[test]
    fn ticket_menu_builder_includes_pause_resume_and_active_detail() {
        let active = TicketMenuContext {
            ticket_gid: "g-active".to_string(),
            ticket_key: "TP-699".to_string(),
            ticket_name: "Active run".to_string(),
            stage: "in_progress".to_string(),
            is_active_run: true,
            can_pause: true,
            can_drop: true,
            ..Default::default()
        };
        let active_items = build_ticket_menu_items(&active);
        let (pause_disabled, _, pause_action) = find_action(&active_items, "일시정지").unwrap();
        assert!(!pause_disabled);
        assert!(matches!(
            pause_action,
            ContextMenuAction::PauseTicket { ticket_gid } if ticket_gid == "g-active"
        ));
        let (_, _, detail_action) = find_action(&active_items, "상세 열기").unwrap();
        assert!(matches!(
            detail_action,
            ContextMenuAction::OpenTicketDetail(payload)
                if payload.is_active_run && payload.ticket_gid == "g-active"
        ));

        let paused = TicketMenuContext {
            ticket_gid: "g-paused".to_string(),
            ticket_key: "TP-700".to_string(),
            stage: "blocked".to_string(),
            is_blocked: true,
            is_paused: true,
            can_resume: true,
            busy: true,
            ..Default::default()
        };
        let paused_items = build_ticket_menu_items(&paused);
        let (resume_disabled, _, resume_action) =
            find_action(&paused_items, "이어서 실행").unwrap();
        assert!(resume_disabled);
        assert!(matches!(
            resume_action,
            ContextMenuAction::ResumeTicket { ticket_gid } if ticket_gid == "g-paused"
        ));
    }

    #[test]
    fn milestone_menu_builder_respects_done_busy_and_detail_states() {
        let active_list = MilestoneMenuContext {
            parent_gid: "ms-1".to_string(),
            branch: "milestone/gh-acme-app-634".to_string(),
            issue_url: Some("https://github.com/acme/app/issues/634".to_string()),
            pr_links: vec![(
                Some("app".to_string()),
                Some(650),
                "https://github.com/acme/app/pull/650".to_string(),
            )],
            has_open_ms: true,
            is_done: false,
            busy_subtasks_count: 0,
            action_busy: false,
            in_detail: false,
        };
        let list_items = build_milestone_menu_items(&active_list);
        assert_eq!(
            action_labels(&list_items),
            vec![
                "마일스톤 열기",
                "마일스톤 작업 완료",
                "마일스톤 이슈 브라우저에서 열기",
                "마일스톤 PR #650 브라우저에서 열기",
                "마일스톤 브랜치명 복사",
            ]
        );
        let (done_disabled, _, done_action) =
            find_action(&list_items, "마일스톤 작업 완료").unwrap();
        assert!(!done_disabled);
        assert!(matches!(
            done_action,
            ContextMenuAction::RequestMilestoneDone { parent_gid } if parent_gid == "ms-1"
        ));

        // Busy subtasks disable "마일스톤 작업 완료"
        let with_busy_subtasks = MilestoneMenuContext {
            busy_subtasks_count: 2,
            ..active_list.clone()
        };
        let busy_items = build_milestone_menu_items(&with_busy_subtasks);
        let (done_disabled, _, _) = find_action(&busy_items, "마일스톤 작업 완료").unwrap();
        assert!(done_disabled);

        // Done milestone in detail view omits "마일스톤 열기" and offers "마일스톤 완료 취소"
        let done_detail = MilestoneMenuContext {
            is_done: true,
            in_detail: true,
            ..active_list.clone()
        };
        let detail_items = build_milestone_menu_items(&done_detail);
        assert_eq!(
            action_labels(&detail_items),
            vec![
                "마일스톤 완료 취소",
                "마일스톤 이슈 브라우저에서 열기",
                "마일스톤 PR #650 브라우저에서 열기",
                "마일스톤 브랜치명 복사",
            ]
        );
        let (cancel_disabled, _, cancel_action) =
            find_action(&detail_items, "마일스톤 완료 취소").unwrap();
        assert!(!cancel_disabled);
        assert!(matches!(
            cancel_action,
            ContextMenuAction::CancelMilestoneDone { parent_gid } if parent_gid == "ms-1"
        ));

        // Finished milestone omits done/cancel and disables missing issue URL / branch
        let finished = MilestoneMenuContext {
            has_open_ms: false,
            issue_url: None,
            pr_links: Vec::new(),
            branch: String::new(),
            in_detail: true,
            ..active_list.clone()
        };
        let finished_items = build_milestone_menu_items(&finished);
        assert_eq!(
            action_labels(&finished_items),
            vec!["마일스톤 이슈 브라우저에서 열기", "마일스톤 브랜치명 복사"]
        );
        assert!(find_action(&finished_items, "마일스톤 이슈 브라우저에서 열기").unwrap().0);
        assert!(find_action(&finished_items, "마일스톤 브랜치명 복사").unwrap().0);

        // Multi-repo milestone distinguishes PR labels by repo name
        let multi_repo = MilestoneMenuContext {
            pr_links: vec![
                (
                    Some("web".to_string()),
                    Some(12),
                    "https://github.com/acme/web/pull/12".to_string(),
                ),
                (
                    Some("api".to_string()),
                    Some(12),
                    "https://github.com/acme/api/pull/12".to_string(),
                ),
            ],
            in_detail: true,
            ..active_list.clone()
        };
        let multi_items = build_milestone_menu_items(&multi_repo);
        assert!(find_action(&multi_items, "마일스톤 PR #12 (web) 브라우저에서 열기").is_some());
        assert!(find_action(&multi_items, "마일스톤 PR #12 (api) 브라우저에서 열기").is_some());
    }

    #[test]
    fn release_row_menu_builder_covers_diff_ticket_history_and_commit_rows() {
        // Staging diff card with immediate deploy, compare URL, and staging_head SHA
        let diff_ctx = ReleaseRowMenuContext {
            deploy_actions: vec![ReleaseDeployMenuAction::All {
                repo: "app".to_string(),
                source: "diff-all-ask",
            }],
            deploy_busy: false,
            diff_url: Some("https://github.com/acme/app/compare/main...staging".to_string()),
            pr_url: None,
            pr_label: None,
            commit_url: None,
            commit_sha: Some("abcdef1234567890".to_string()),
        };
        let diff_items = build_release_row_menu_items(&diff_ctx);
        assert_eq!(
            action_labels(&diff_items),
            vec![
                "staging 전체 → prod 배포 요청",
                "staging diff 브라우저에서 열기",
                "커밋 SHA 복사",
            ]
        );
        let (deploy_disabled, _, deploy_action) =
            find_action(&diff_items, "staging 전체 → prod 배포 요청").unwrap();
        assert!(!deploy_disabled);
        assert!(matches!(
            deploy_action,
            ContextMenuAction::RequestReleaseDeploy(ReleaseDeployMenuAction::All { repo, .. })
            if repo == "app"
        ));
        let (sha_disabled, _, sha_action) = find_action(&diff_items, "커밋 SHA 복사").unwrap();
        assert!(!sha_disabled);
        assert!(matches!(
            sha_action,
            ContextMenuAction::CopyText { text, .. } if text == "abcdef1234567890"
        ));

        // Ticket deploy candidate with staging + direct actions while busy
        let ticket_ctx = ReleaseRowMenuContext {
            deploy_actions: vec![
                ReleaseDeployMenuAction::TicketStaging {
                    ticket_gid: "t-1".to_string(),
                    pr_url: "https://github.com/acme/app/pull/10".to_string(),
                    is_preview: false,
                },
                ReleaseDeployMenuAction::TicketDirect {
                    ticket_gid: "t-1".to_string(),
                    pr_url: "https://github.com/acme/app/pull/10".to_string(),
                },
            ],
            deploy_busy: true,
            diff_url: Some("https://github.com/acme/app/compare/main...staging".to_string()),
            pr_url: Some("https://github.com/acme/app/pull/10".to_string()),
            pr_label: Some("PR #10 브라우저에서 열기".to_string()),
            commit_url: None,
            commit_sha: Some("1234567890abcdef".to_string()),
        };
        let ticket_items = build_release_row_menu_items(&ticket_ctx);
        assert_eq!(
            action_labels(&ticket_items),
            vec![
                "staging 머지 배포 요청",
                "prod 직행 배포 요청",
                "staging diff 브라우저에서 열기",
                "PR #10 브라우저에서 열기",
                "커밋 SHA 복사",
            ]
        );
        assert!(find_action(&ticket_items, "staging 머지 배포 요청").unwrap().0);
        assert!(find_action(&ticket_items, "prod 직행 배포 요청").unwrap().0);

        // History row without merge_sha disables SHA copy
        let history_no_sha = ReleaseRowMenuContext {
            deploy_actions: Vec::new(),
            deploy_busy: false,
            diff_url: None,
            pr_url: Some("https://github.com/acme/app/pull/11".to_string()),
            pr_label: Some("배포 PR #11 브라우저에서 열기".to_string()),
            commit_url: None,
            commit_sha: None,
        };
        let hist_items = build_release_row_menu_items(&history_no_sha);
        assert_eq!(
            action_labels(&hist_items),
            vec!["배포 PR #11 브라우저에서 열기", "커밋 SHA 복사"]
        );
        assert!(find_action(&hist_items, "커밋 SHA 복사").unwrap().0);

        // Diff item commit row opens commit URL and copies SHA
        let commit_item = ReleaseRowMenuContext {
            deploy_actions: Vec::new(),
            deploy_busy: false,
            diff_url: None,
            pr_url: None,
            pr_label: None,
            commit_url: Some("https://github.com/acme/app/commit/deadbeef".to_string()),
            commit_sha: Some("deadbeef".to_string()),
        };
        let commit_items = build_release_row_menu_items(&commit_item);
        assert_eq!(
            action_labels(&commit_items),
            vec!["커밋 브라우저에서 열기", "커밋 SHA 복사"]
        );
        assert!(!find_action(&commit_items, "커밋 SHA 복사").unwrap().0);
    }
}
