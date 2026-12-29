use crate::context_menu::{TextInputTarget, with_text_input_context_menu};
use crate::shell::DesktopShell;
use crate::theme::TpTheme;
use crate::ui::text_secondary_size;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, IconName, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, hsla,
    prelude::FluentBuilder as _, px, rems,
};
use tp_core::{
    PaletteInput, PaletteItem, PaletteKind, build_palette_items, filter_palette_items,
};

pub const PALETTE_MAX_RESULTS: usize = 40;

#[derive(Debug, Clone, Default)]
pub struct CommandPaletteState {
    pub open: bool,
    pub query: String,
    pub selected_index: usize,
}

impl CommandPaletteState {
    pub fn reset(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected_index = 0;
    }
}

pub fn current_palette_results(shell: &DesktopShell) -> Vec<PaletteItem> {
    let profiles = shell.all_profiles();
    let starred_ids = shell
        .active_profile_id
        .as_deref()
        .map(|id| shell.starred_projects_for(id))
        .unwrap_or_default();
    let all = build_palette_items(&PaletteInput {
        projects: &shell.chat_state.projects,
        starred_project_ids: &starred_ids,
        dashboard: shell.dashboard_state.as_ref(),
        profiles: &profiles,
        active_profile_id: shell.active_profile_id.as_deref(),
    });
    filter_palette_items(&all, &shell.palette_state.query, PALETTE_MAX_RESULTS)
}

fn palette_item_icon(item: &PaletteItem) -> IconName {
    match item.kind {
        PaletteKind::Project => {
            if item.starred {
                IconName::StarFill
            } else {
                IconName::Folder
            }
        }
        PaletteKind::Screen => match item.id.as_str() {
            "screen:inbox" => IconName::Inbox,
            "screen:board" => IconName::LayoutDashboard,
            "screen:tickets" => IconName::Info,
            "screen:blocked" => IconName::TriangleAlert,
            "screen:milestones" => IconName::Network,
            "screen:release" => IconName::ArrowUp,
            "screen:office" => IconName::LayoutDashboard,
            "screen:automations" => IconName::Bot,
            "screen:gardener" => IconName::CircleCheck,
            "screen:monitoring" | "screen:metrics" | "screen:model-eval" => IconName::LayoutDashboard,
            "screen:reviews" => IconName::CircleCheck,
            "screen:dispatch" | "screen:cleanup" | "screen:log" | "screen:help" => IconName::Info,
            "screen:deploy" => IconName::ArrowUp,
            "screen:system-jobs" => IconName::Settings2,
            "screen:history" => IconName::Settings,
            "screen:settings" => IconName::Settings,
            _ => IconName::LayoutDashboard,
        },
        PaletteKind::Ticket => IconName::Check,
        PaletteKind::Milestone => IconName::Network,
        PaletteKind::Profile => IconName::Bot,
    }
}

pub fn render_command_palette(
    shell: &DesktopShell,
    palette_input: &Entity<InputState>,
    _window: &mut Window,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let items = current_palette_results(shell);
    let selected = if items.is_empty() {
        0
    } else {
        shell.palette_state.selected_index.min(items.len() - 1)
    };

    let mut list = v_flex()
        .id("command-palette-list")
        .w_full()
        .max_h(rems(26.0))
        .overflow_y_scrollbar()
        .p_2()
        .gap_0p5();

    if items.is_empty() {
        list = list.child(
            div()
                .w_full()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("찾는 항목이 없어요."),
        );
    } else {
        for (idx, item) in items.iter().enumerate() {
            let is_selected = idx == selected;
            let target = item.target.clone();
            let icon = palette_item_icon(item);
            let icon_color = if item.kind == PaletteKind::Project && item.starred {
                palette.warning.s500
            } else if is_selected {
                palette.primary
            } else {
                palette.text_muted
            };

            list = list.child(
                h_flex()
                    .id(("palette-item", idx))
                    .cursor_pointer()
                    .w_full()
                    .items_center()
                    .gap_2p5()
                    .rounded_lg()
                    .px_3()
                    .py_2()
                    .bg(if is_selected {
                        palette.primary_scale.s50
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| {
                        if is_selected {
                            s
                        } else {
                            s.bg(palette.grey.s50)
                        }
                    })
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.palette_state.selected_index != idx {
                            this.palette_state.selected_index = idx;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_palette_target(target.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(icon_color)
                            .child(Icon::new(icon).size(rems(1.0))),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(if is_selected {
                                        palette.primary_scale.s700
                                    } else {
                                        palette.text_main
                                    })
                                    .truncate()
                                    .child(item.label.clone()),
                            )
                            .when(!item.subtitle.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(rems(0.72))
                                        .text_color(palette.text_muted)
                                        .truncate()
                                        .child(item.subtitle.clone()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(rems(0.72))
                            .text_color(palette.text_muted)
                            .child(item.hint.clone()),
                    ),
            );
        }
    }

    let modal_card = v_flex()
        .id("command-palette-card")
        .w(rems(36.0))
        .max_w(px(620.0))
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .shadow_xl()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
            match ev.keystroke.key.as_str() {
                "escape" => {
                    this.close_command_palette(window, cx);
                    cx.stop_propagation();
                }
                "down" => {
                    this.move_palette_selection(1, cx);
                    cx.stop_propagation();
                }
                "up" => {
                    this.move_palette_selection(-1, cx);
                    cx.stop_propagation();
                }
                "enter" => {
                    this.activate_selected_palette_item(window, cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
        }))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(palette.border)
                .px_3p5()
                .py_2p5()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(palette.text_muted)
                        .child(Icon::new(IconName::Search).size(rems(1.0))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(with_text_input_context_menu(
                            TextInputTarget::CommandPalette,
                            Input::new(palette_input).appearance(false),
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .rounded_md()
                        .border_1()
                        .border_color(palette.border)
                        .px_1p5()
                        .py_0p5()
                        .text_size(rems(0.7))
                        .text_color(palette.text_muted)
                        .child("Esc"),
                ),
        )
        .child(list)
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .border_t_1()
                .border_color(palette.border)
                .bg(palette.background)
                .px_3p5()
                .py_1p5()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("↑↓ 이동 · Enter 열기 · Esc 닫기")
                .child(format!("{}개 결과", items.len())),
        );

    div()
        .id("command-palette-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .items_center()
        .pt(rems(5.5))
        .px_4()
        .bg(hsla(0.0, 0.0, 0.0, 0.42))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.close_command_palette(window, cx);
            }),
        )
        .child(modal_card)
        .into_any_element()
}
