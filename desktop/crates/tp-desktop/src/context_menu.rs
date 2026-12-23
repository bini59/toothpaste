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
use tp_core::HtmlArtifactKind;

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
pub enum ContextMenuAction {
    CopyText {
        text: String,
        notice: Option<String>,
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
}
