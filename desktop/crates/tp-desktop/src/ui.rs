use crate::theme::{TpPalette, TpTheme, profile_color_tokens};
use chrono::{DateTime, Utc};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis};
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{IconName, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, ClipboardItem, ElementId, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Rems, RenderOnce, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, relative, rems,
};
use std::rc::Rc;
use tp_core::ProfileColor;

/// Horizontal-only scrolling container that does NOT intercept plain vertical
/// mouse-wheel events.
///
/// `gpui-component`'s `overflow_x_scrollbar()` installs `ScrollableMask::vertical_wheel`
/// in the capture phase, which hijacks vertical wheel events into horizontal scrolling
/// and stops propagation before an ancestor vertical scroller can receive them.
///
/// Always use `HorizontalScrollRow` instead of `.overflow_x_scrollbar()` or raw
/// `.overflow_x_scroll()` so vertical wheel events continue reaching ancestor
/// `.overflow_y_scrollbar()` containers.
#[derive(IntoElement)]
pub struct HorizontalScrollRow {
    id: ElementId,
    gap: Option<Rems>,
    padding: Option<Rems>,
    pb: Option<Rems>,
    children: Vec<AnyElement>,
}

impl HorizontalScrollRow {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            gap: None,
            padding: None,
            pb: None,
            children: Vec::new(),
        }
    }

    pub fn gap(mut self, gap: Rems) -> Self {
        self.gap = Some(gap);
        self
    }

    pub fn p(mut self, padding: Rems) -> Self {
        self.padding = Some(padding);
        self
    }

    pub fn pb(mut self, pb: Rems) -> Self {
        self.pb = Some(pb);
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl RenderOnce for HorizontalScrollRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scroll_handle = window
            .use_keyed_state((self.id.clone(), "scroll-handle"), cx, |_, _| {
                ScrollHandle::default()
            })
            .read(cx)
            .clone();

        let area_id = (self.id.clone(), "area");
        let content_id = (self.id.clone(), "content");
        let scrollbar_id = (self.id.clone(), "scrollbar");

        let mut content = h_flex()
            .id(content_id)
            .flex_none()
            .w_auto()
            .min_w_full()
            .items_start();
        if let Some(gap) = self.gap {
            content = content.gap(gap);
        }
        if let Some(padding) = self.padding {
            content = content.p(padding);
        }
        if let Some(pb) = self.pb {
            content = content.pb(pb);
        }
        let content = content.children(self.children);

        let scroll_area = Scrollbar::bind_scroll_parent(
            div()
                .id(area_id)
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .track_scroll(&scroll_handle)
                .child(content),
            Rc::new(scroll_handle.clone()),
            ScrollbarAxis::Horizontal,
        );

        div()
            .id(self.id)
            .relative()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .overflow_x_hidden()
            .child(scroll_area)
            .child(
                div().absolute().inset_0().child(
                    Scrollbar::horizontal(&scroll_handle)
                        .id(scrollbar_id)
                        .viewport_from_layout(),
                ),
            )
    }
}

/// Compute the minimum table width (in `px` or `rems`, matching the inputs) from
/// column widths, inter-column gap, and per-side horizontal row padding so that
/// columns never clip inside a horizontal scroll container.
pub fn table_min_width(columns: &[f32], gap: f32, horizontal_padding: f32) -> f32 {
    let cols_sum: f32 = columns.iter().copied().sum();
    let gaps_sum = if columns.len() > 1 {
        gap * (columns.len() - 1) as f32
    } else {
        0.0
    };
    cols_sum + gaps_sum + horizontal_padding * 2.0
}

/// Compute the minimum outer width (in `px`) of a bordered card with symmetric
/// horizontal padding so that a fixed-width child (e.g. a chart canvas) never
/// overflows the card's inner width when the card shrinks to its `min_w`.
pub const fn card_min_width_px(content_w: f32, horizontal_padding: f32, border: f32) -> f32 {
    content_w + horizontal_padding * 2.0 + border * 2.0
}

/// Compute the inner content width (in `px`) available inside a bordered card
/// with symmetric horizontal padding at a given outer width.
#[cfg(test)]
pub const fn card_inner_width_px(card_width: f32, horizontal_padding: f32, border: f32) -> f32 {
    card_width - horizontal_padding * 2.0 - border * 2.0
}

/// Tracks pending model -> GPUI `InputState`/`TextareaState` synchronization
/// when async handlers mutate input-backed fields without `&mut Window`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PendingInputSync {
    pending: bool,
    syncing: bool,
}

impl PendingInputSync {
    /// Queue a model -> widget sync for the next render pass.
    pub fn mark_pending(&mut self) {
        self.pending = true;
    }

    /// Clear any queued widget sync (e.g. when widget was updated directly).
    pub fn clear_pending(&mut self) {
        self.pending = false;
    }

    /// Reset both pending and syncing flags (e.g. on modal or profile reset).
    pub fn reset(&mut self) {
        self.pending = false;
        self.syncing = false;
    }

    /// Whether a model -> widget sync is currently queued.
    pub const fn is_pending(&self) -> bool {
        self.pending
    }

    /// Whether a programmatic `set_value` sync is currently in progress.
    #[cfg(test)]
    pub const fn is_syncing(&self) -> bool {
        self.syncing
    }

    /// Whether input change listeners should ignore events (during an active
    /// programmatic `set_value` or while a queued sync has not yet flushed).
    pub const fn should_ignore_change(&self) -> bool {
        self.syncing || self.pending
    }

    /// Consume the pending flag and return `true` iff a sync was queued.
    pub fn take_pending(&mut self) -> bool {
        std::mem::take(&mut self.pending)
    }

    /// Mark programmatic `set_value` sync started.
    pub fn begin_sync(&mut self) {
        self.syncing = true;
    }

    /// Mark programmatic `set_value` sync finished.
    pub fn end_sync(&mut self) {
        self.syncing = false;
    }
}

/// 13px at 100% scale (scales with window rem size).
#[inline]
pub fn text_secondary_size() -> Rems {
    rems(0.8125)
}

/// 12px at 100% scale for compact pill badges (scales with window rem size).
#[inline]
pub fn text_badge_size() -> Rems {
    rems(0.75)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillTone {
    Neutral,
    Primary,
    Info,
    Success,
    Warning,
    Danger,
}

impl PillTone {
    pub fn colors(self, palette: &TpPalette) -> (Hsla, Hsla) {
        match self {
            Self::Neutral => (palette.grey.s100, palette.grey.s700),
            Self::Primary => (palette.primary_scale.s100, palette.primary_scale.s800),
            Self::Info => (palette.info.s100, palette.info.s800),
            Self::Success => (palette.success.s100, palette.success.s800),
            Self::Warning => (palette.warning.s100, palette.warning.s800),
            Self::Danger => (palette.danger.s100, palette.danger.s800),
        }
    }
}

pub fn pill_badge(
    text: impl Into<String>,
    tone: PillTone,
    palette: &TpPalette,
    icon: Option<IconName>,
) -> AnyElement {
    let (bg, fg) = tone.colors(palette);
    h_flex()
        .gap_1()
        .items_center()
        .rounded_full()
        .bg(bg)
        .text_color(fg)
        .px_2p5()
        .py(rems(0.1875))
        .text_size(text_badge_size())
        .font_semibold()
        .when_some(icon, |el, ic| el.child(ic))
        .child(text.into())
        .into_any_element()
}

pub fn help_tip_badge(
    id: impl Into<ElementId>,
    tooltip_text: impl Into<String>,
    palette: &TpPalette,
) -> AnyElement {
    let tip = tooltip_text.into();
    h_flex()
        .id(id)
        .items_center()
        .justify_center()
        .size(rems(1.125))
        .rounded_full()
        .border_1()
        .border_color(palette.border)
        .bg(palette.grey.s100)
        .text_size(rems(0.6875))
        .font_bold()
        .text_color(palette.text_muted)
        .cursor_default()
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child("?")
        .into_any_element()
}

pub fn server_color_badge(name: &str, color: ProfileColor, palette: &TpPalette) -> AnyElement {
    let tokens = profile_color_tokens(palette, color);
    h_flex()
        .gap_1p5()
        .items_center()
        .rounded_full()
        .bg(tokens.badge_bg)
        .text_color(tokens.badge_fg)
        .px_2p5()
        .py(rems(0.1875))
        .text_size(text_badge_size())
        .font_semibold()
        .child(div().size(rems(0.45)).rounded_full().bg(tokens.dot))
        .child(name.to_string())
        .into_any_element()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToggleSwitchStyle {
    pub track_bg: Hsla,
    pub track_hover_bg: Hsla,
    pub track_border: Hsla,
    pub thumb_bg: Hsla,
    pub thumb_border: Hsla,
    pub label_color: Hsla,
    pub thumb_on_right: bool,
    pub opacity: f32,
}

pub fn toggle_switch_style(
    checked: bool,
    disabled: bool,
    palette: &TpPalette,
) -> ToggleSwitchStyle {
    let (track_bg, track_hover_bg, track_border) = if checked {
        (
            palette.primary,
            if palette.is_dark {
                palette.primary_scale.s400
            } else {
                palette.primary_scale.s500
            },
            palette.primary,
        )
    } else {
        (palette.grey.s300, palette.grey.s400, palette.grey.s400)
    };
    let thumb_border = if checked {
        if palette.is_dark {
            palette.primary_scale.s200
        } else {
            palette.primary_scale.s700
        }
    } else {
        palette.grey.s400
    };
    let label_color = if checked {
        palette.text_main
    } else {
        palette.text_muted
    };
    ToggleSwitchStyle {
        track_bg,
        track_hover_bg,
        track_border,
        thumb_bg: palette.white,
        thumb_border,
        label_color,
        thumb_on_right: checked,
        opacity: if disabled { 0.5 } else { 1.0 },
    }
}

/// Shared pill-shaped slider switch driven strictly by `TpPalette` tokens.
pub fn toggle_switch(
    id: impl Into<ElementId>,
    checked: bool,
    label: impl Into<SharedString>,
    palette: &TpPalette,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    toggle_switch_disabled(id, checked, false, label, palette, on_toggle)
}

/// Shared pill-shaped slider switch with explicit disabled state.
pub fn toggle_switch_disabled(
    id: impl Into<ElementId>,
    checked: bool,
    disabled: bool,
    label: impl Into<SharedString>,
    palette: &TpPalette,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let style = toggle_switch_style(checked, disabled, palette);
    let label = label.into();
    let has_label = !label.is_empty();
    let element_id = id.into();
    let group_name: SharedString = format!("tp-switch-{element_id:?}").into();
    let track = h_flex()
        .flex_shrink_0()
        .items_center()
        .w(rems(2.375))
        .h(rems(1.375))
        .p(rems(0.125))
        .rounded_full()
        .border_1()
        .border_color(style.track_border)
        .bg(style.track_bg)
        .when(style.thumb_on_right, |t| t.justify_end())
        .when(!style.thumb_on_right, |t| t.justify_start())
        .when(!disabled, |t| {
            t.group_hover(group_name.clone(), |s| s.bg(style.track_hover_bg))
        })
        .child(
            div()
                .flex_shrink_0()
                .size(rems(1.0))
                .rounded_full()
                .border_1()
                .border_color(style.thumb_border)
                .bg(style.thumb_bg),
        );

    h_flex()
        .id(element_id)
        .self_start()
        .group(group_name)
        .items_center()
        .gap_2()
        .when(!disabled, |el| el.cursor_pointer())
        .when(disabled, |el| el.opacity(style.opacity))
        .when(!disabled, |el| {
            el.on_click(move |ev, window, cx| on_toggle(ev, window, cx))
        })
        .child(track)
        .when(has_label, |el| {
            el.child(
                div()
                    .whitespace_nowrap()
                    .text_size(text_secondary_size())
                    .when(checked, |d| d.font_semibold())
                    .text_color(style.label_color)
                    .child(label),
            )
        })
        .into_any_element()
}

#[derive(Debug, Clone)]
pub struct SegmentedOption<T> {
    pub value: T,
    pub label: SharedString,
}

impl<T> SegmentedOption<T> {
    pub fn new(value: T, label: impl Into<SharedString>) -> Self {
        Self {
            value,
            label: label.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentedControlStyle {
    pub container_bg: Hsla,
    pub container_border: Hsla,
    pub active_bg: Hsla,
    pub active_fg: Hsla,
    pub active_border: Hsla,
    pub inactive_fg: Hsla,
    pub inactive_hover_bg: Hsla,
    pub inactive_hover_fg: Hsla,
}

pub fn segmented_control_style(palette: &TpPalette) -> SegmentedControlStyle {
    SegmentedControlStyle {
        container_bg: palette.grey.s100,
        container_border: if palette.is_dark {
            palette.grey.s200
        } else {
            palette.border
        },
        active_bg: palette.primary,
        active_fg: palette.white,
        active_border: palette.primary,
        inactive_fg: palette.text_muted,
        inactive_hover_bg: palette.grey.s200,
        inactive_hover_fg: palette.text_main,
    }
}

/// Shared segmented control for mutually exclusive modes.
pub fn segmented_control<T: Clone + PartialEq + 'static>(
    id: impl Into<SharedString>,
    options: &[SegmentedOption<T>],
    selected: &T,
    palette: &TpPalette,
    on_select: impl Fn(T, &ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    segmented_control_disabled(id, options, selected, false, palette, on_select)
}

/// Shared segmented control with explicit disabled state.
pub fn segmented_control_disabled<T: Clone + PartialEq + 'static>(
    id: impl Into<SharedString>,
    options: &[SegmentedOption<T>],
    selected: &T,
    disabled: bool,
    palette: &TpPalette,
    on_select: impl Fn(T, &ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let base_id: SharedString = id.into();
    let style = segmented_control_style(palette);
    let on_select = Rc::new(on_select);

    h_flex()
        .id(base_id.clone())
        .self_start()
        .flex_wrap()
        .items_center()
        .gap_0p5()
        .rounded_lg()
        .border_1()
        .border_color(style.container_border)
        .bg(style.container_bg)
        .p(rems(0.1875))
        .when(disabled, |el| el.opacity(0.5))
        .children(options.iter().enumerate().map(|(idx, opt)| {
            let active = &opt.value == selected;
            let val = opt.value.clone();
            let cb = Rc::clone(&on_select);
            let item_id: ElementId = SharedString::from(format!("{base_id}-{idx}")).into();
            div()
                .id(item_id)
                .rounded_md()
                .px_2p5()
                .py(rems(0.25))
                .border_1()
                .text_size(text_badge_size())
                .whitespace_nowrap()
                .when(active, |el| {
                    el.bg(style.active_bg)
                        .border_color(style.active_border)
                        .text_color(style.active_fg)
                        .font_semibold()
                })
                .when(!active, |el| {
                    el.border_color(gpui_kit::transparent_black())
                        .text_color(style.inactive_fg)
                        .font_medium()
                        .when(!disabled, |el| {
                            el.hover(|s| {
                                s.bg(style.inactive_hover_bg)
                                    .text_color(style.inactive_hover_fg)
                            })
                        })
                })
                .when(!disabled, |el| {
                    el.cursor_pointer().on_click(move |ev, window, cx| {
                        cb(val.clone(), ev, window, cx);
                    })
                })
                .child(opt.label.clone())
        }))
        .into_any_element()
}

pub fn send_shortcut_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd+Enter"
    } else {
        "Ctrl+Enter"
    }
}

/// Wrap raw code text in a CommonMark fenced code block so `TextView::markdown`
/// preserves indentation, newlines, and literal markdown characters verbatim
/// while allowing mouse drag selection and Cmd/Ctrl+C copy.
pub fn markdown_fenced_code_block(code: &str) -> String {
    let mut max_backticks = 0usize;
    let mut current_run = 0usize;
    for byte in code.bytes() {
        if byte == b'`' {
            current_run += 1;
            if current_run > max_backticks {
                max_backticks = current_run;
            }
        } else {
            current_run = 0;
        }
    }
    let fence = "`".repeat(max_backticks.max(2) + 1);
    if code.is_empty() {
        format!("{fence}\n{fence}")
    } else {
        format!("{fence}\n{code}\n{fence}")
    }
}

/// Render code block text inside a selectable `TextView` that preserves
/// monospace typography, whitespace/indentation, and unwrapped horizontal
/// layout for scrolling containers.
pub fn selectable_code_block(
    id: impl Into<ElementId>,
    code: &str,
    theme: &TpTheme,
    font_size: Rems,
) -> AnyElement {
    let code_block_style = StyleRefinement::default()
        .p_0()
        .border_0()
        .rounded_none()
        .bg(gpui_kit::transparent_black())
        .w_auto()
        .min_w_full()
        .font_family(theme.typography.mono_family.clone())
        .text_size(font_size)
        .text_color(theme.palette.text_main)
        .whitespace_nowrap();

    TextView::markdown(id, markdown_fenced_code_block(code))
        .selectable(true)
        .style(TextViewStyle::default().code_block(code_block_style))
        .into_any_element()
}

/// Compact `?` circular badge that displays supplementary help text in a tooltip.
pub fn help_tooltip_badge(
    id: impl Into<ElementId>,
    tip: impl Into<SharedString>,
    palette: &TpPalette,
) -> AnyElement {
    let tip_str: SharedString = tip.into();
    let hover_bg = palette.grey.s200;
    let hover_fg = palette.text_main;
    h_flex()
        .id(id)
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(rems(1.05))
        .rounded_full()
        .border_1()
        .border_color(palette.border)
        .bg(palette.grey.s100)
        .text_size(rems(0.6875))
        .font_semibold()
        .text_color(palette.text_muted)
        .cursor_default()
        .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
        .tooltip(move |window, cx| Tooltip::new(tip_str.clone()).build(window, cx))
        .child("?")
        .into_any_element()
}

/// Monospace command chip that copies its text to the clipboard on click.
pub fn copy_command_chip(
    id: impl Into<ElementId>,
    cmd: impl Into<String>,
    theme: &TpTheme,
) -> AnyElement {
    let palette = &theme.palette;
    let cmd_str = cmd.into();
    let cmd_copy = cmd_str.clone();
    let hover_bg = palette.grey.s100;
    let hover_border = palette.grey.s300;
    h_flex()
        .id(id)
        .items_center()
        .gap_1p5()
        .rounded_md()
        .border_1()
        .border_color(palette.border)
        .bg(palette.grey.s50)
        .px_2()
        .py(rems(0.125))
        .font_family(theme.typography.mono_family.clone())
        .text_xs()
        .text_color(palette.text_main)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).border_color(hover_border))
        .tooltip(|window, cx| Tooltip::new("클릭하여 명령 복사").build(window, cx))
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(cmd_copy.clone()));
        })
        .child(cmd_str)
        .child(div().text_color(palette.text_muted).child(IconName::Copy))
        .into_any_element()
}

/// Numeric input paired with a unit suffix (`%`, `분`, `개`, …) and range/default hint.
pub fn unit_input_row(
    input: AnyElement,
    width_px: f32,
    unit: &str,
    hint: Option<&str>,
    palette: &TpPalette,
) -> AnyElement {
    let has_unit = !unit.is_empty();
    let unit_str = unit.to_string();
    h_flex()
        .gap_2()
        .items_center()
        .flex_wrap()
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .child(div().w(px(width_px)).child(input))
                .when(has_unit, |row| {
                    row.child(
                        div()
                            .rounded_md()
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.grey.s50)
                            .px_2()
                            .py_1()
                            .text_xs()
                            .font_medium()
                            .text_color(palette.text_muted)
                            .child(unit_str),
                    )
                }),
        )
        .when_some(hint, |row, h| {
            row.child(
                div()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child(h.to_string()),
            )
        })
        .into_any_element()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentPriorityTier {
    Global,
    Repo,
    Chat,
}

/// Compute the 3-tier labels for `agent_priority_chips`.
pub fn agent_priority_tier_labels(pool_count: usize) -> [(AgentPriorityTier, String); 3] {
    let global_label = if pool_count > 0 {
        format!("전역 풀({pool_count}개)")
    } else {
        "전역 기본".to_string()
    };
    [
        (AgentPriorityTier::Global, global_label),
        (AgentPriorityTier::Repo, "레포 단일".to_string()),
        (AgentPriorityTier::Chat, "대화별 선택".to_string()),
    ]
}

/// Breadcrumb chip hierarchy: `전역 풀(N개) → 레포 단일 → 대화별 선택` with `적용 중` highlight.
pub fn agent_priority_chips(
    id_prefix: &'static str,
    pool_count: usize,
    active: AgentPriorityTier,
    tip: Option<&str>,
    palette: &TpPalette,
) -> AnyElement {
    let tiers = agent_priority_tier_labels(pool_count);
    h_flex()
        .gap_1p5()
        .items_center()
        .flex_wrap()
        .children(tiers.into_iter().enumerate().map(|(idx, (tier, label))| {
            let is_active = tier == active;
            h_flex()
                .gap_1p5()
                .items_center()
                .when(idx > 0, |row| {
                    row.child(div().text_xs().text_color(palette.text_muted).child("→"))
                })
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .rounded_lg()
                        .border_1()
                        .px_2p5()
                        .py_1()
                        .text_xs()
                        .font_medium()
                        .when(is_active, |el| {
                            el.border_color(palette.primary_scale.s300)
                                .bg(palette.primary_scale.s50)
                                .text_color(palette.primary_scale.s800)
                        })
                        .when(!is_active, |el| {
                            el.border_color(palette.border)
                                .bg(palette.grey.s50)
                                .text_color(palette.text_muted)
                        })
                        .child(label)
                        .when(is_active, |el| {
                            el.child(pill_badge("적용 중", PillTone::Info, palette, None))
                        }),
                )
        }))
        .when_some(tip, |row, t| {
            row.child(help_tooltip_badge(
                format!("{id_prefix}-priority-tip"),
                t.to_string(),
                palette,
            ))
        })
        .into_any_element()
}

/// Format remaining seconds as `MM:SS`.
pub fn format_countdown_mm_ss(remaining_secs: u64) -> String {
    let mins = remaining_secs / 60;
    let secs = remaining_secs % 60;
    format!("{mins:02}:{secs:02}")
}

/// Countdown progress bar for device-login code expiration.
pub fn code_expiry_bar(
    remaining_secs: u64,
    total_secs: u64,
    palette: &TpPalette,
    mono_family: &str,
) -> AnyElement {
    let safe_total = total_secs.max(1);
    let fraction = (remaining_secs as f32 / safe_total as f32).clamp(0.0, 1.0);
    let urgent = remaining_secs <= 60;
    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .text_xs()
                .child(
                    div()
                        .text_color(palette.text_muted)
                        .child(if remaining_secs > 0 {
                            "인증 대기 중"
                        } else {
                            "코드 만료됨"
                        }),
                )
                .child(
                    div()
                        .font_family(mono_family.to_string())
                        .font_medium()
                        .text_color(if urgent {
                            palette.warning.s700
                        } else {
                            palette.text_main
                        })
                        .child(format!("{} 남음", format_countdown_mm_ss(remaining_secs))),
                ),
        )
        .child(
            div()
                .w_full()
                .h(rems(0.375))
                .rounded_full()
                .bg(palette.grey.s200)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded_full()
                        .bg(if urgent {
                            palette.warning.s500
                        } else {
                            palette.primary
                        }),
                ),
        )
        .into_any_element()
}

pub fn format_relative_time(raw: &str) -> String {
    format_relative_time_from(raw, Utc::now())
}

pub fn format_relative_time_from(raw: &str, now: DateTime<Utc>) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Ok(parsed) = DateTime::parse_from_rfc3339(trimmed) else {
        return trimmed.to_string();
    };
    let delta = now.signed_duration_since(parsed.with_timezone(&Utc));
    let secs = delta.num_seconds();
    if secs < 0 {
        return "방금".to_string();
    }
    if secs < 60 {
        return "방금".to_string();
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("{mins}분 전");
    }
    let hours = mins / 60;
    if hours < 24 {
        return format!("{hours}시간 전");
    }
    let days = hours / 24;
    if days < 30 {
        return format!("{days}일 전");
    }
    parsed.format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn relative_time_formats_recent_and_old_timestamps() {
        let now = Utc.with_ymd_and_hms(2026, 12, 15, 12, 0, 0).unwrap();
        assert_eq!(format_relative_time_from("", now), "");
        assert_eq!(
            format_relative_time_from("2026-12-15T11:59:30Z", now),
            "방금"
        );
        assert_eq!(
            format_relative_time_from("2026-12-15T11:45:00Z", now),
            "15분 전"
        );
        assert_eq!(
            format_relative_time_from("2026-12-15T09:00:00Z", now),
            "3시간 전"
        );
        assert_eq!(
            format_relative_time_from("2026-12-12T12:00:00Z", now),
            "3일 전"
        );
        assert_eq!(
            format_relative_time_from("2026-10-01T12:00:00Z", now),
            "2026-10-01"
        );
    }

    #[test]
    fn send_shortcut_label_matches_platform_modifier() {
        if cfg!(target_os = "macos") {
            assert_eq!(send_shortcut_label(), "Cmd+Enter");
        } else {
            assert_eq!(send_shortcut_label(), "Ctrl+Enter");
        }
    }

    #[test]
    fn markdown_fenced_code_block_preserves_multiline_indentation_and_backticks() {
        assert_eq!(markdown_fenced_code_block(""), "```\n```");
        assert_eq!(
            markdown_fenced_code_block("fn main() {\n    println!(\"hi\");\n}"),
            "```\nfn main() {\n    println!(\"hi\");\n}\n```"
        );
        assert_eq!(
            markdown_fenced_code_block("inline `code` and ``double``"),
            "```\ninline `code` and ``double``\n```"
        );
        assert_eq!(
            markdown_fenced_code_block("```rust\nlet x = 1;\n```"),
            "````\n```rust\nlet x = 1;\n```\n````"
        );
        assert_eq!(
            markdown_fenced_code_block("````\nnested\n````"),
            "`````\n````\nnested\n````\n`````"
        );
    }

    #[test]
    fn toggle_switch_style_contrasts_on_off_and_disabled_across_themes() {
        for palette in [crate::theme::light_palette(), crate::theme::dark_palette()] {
            let on = toggle_switch_style(true, false, &palette);
            let off = toggle_switch_style(false, false, &palette);
            let off_disabled = toggle_switch_style(false, true, &palette);

            assert!(on.thumb_on_right);
            assert!(!off.thumb_on_right);
            assert_eq!(on.track_bg, palette.primary);
            assert_eq!(off.track_bg, palette.grey.s300);
            assert_ne!(on.track_bg, off.track_bg);
            assert_ne!(on.track_hover_bg, on.track_bg);
            assert_ne!(off.track_hover_bg, off.track_bg);
            assert_eq!(on.label_color, palette.text_main);
            assert_eq!(off.label_color, palette.text_muted);
            assert_ne!(on.label_color, off.label_color);
            assert_eq!(on.opacity, 1.0);
            assert_eq!(off_disabled.opacity, 0.5);
        }
    }

    #[test]
    fn segmented_control_style_contrasts_active_and_inactive_across_themes() {
        for palette in [crate::theme::light_palette(), crate::theme::dark_palette()] {
            let style = segmented_control_style(&palette);
            assert_eq!(style.container_bg, palette.grey.s100);
            assert_eq!(style.active_bg, palette.primary);
            assert_eq!(style.active_fg, palette.white);
            assert_ne!(style.container_border, style.container_bg);
            assert_ne!(style.active_bg, style.container_bg);
            assert_ne!(style.active_fg, style.inactive_fg);
            assert_ne!(style.inactive_hover_bg, style.container_bg);
        }
    }

    #[test]
    fn pending_input_sync_tracks_queued_and_active_sync_transitions() {
        let mut sync = PendingInputSync::default();
        assert!(!sync.is_pending());
        assert!(!sync.is_syncing());
        assert!(!sync.should_ignore_change());
        assert!(!sync.take_pending());

        sync.mark_pending();
        assert!(sync.is_pending());
        assert!(sync.should_ignore_change());

        assert!(sync.take_pending());
        assert!(!sync.is_pending());
        assert!(!sync.take_pending());

        sync.begin_sync();
        assert!(sync.is_syncing());
        assert!(sync.should_ignore_change());
        sync.end_sync();
        assert!(!sync.is_syncing());
        assert!(!sync.should_ignore_change());

        sync.mark_pending();
        sync.begin_sync();
        sync.reset();
        assert!(!sync.is_pending());
        assert!(!sync.is_syncing());
        assert!(!sync.should_ignore_change());
    }

    #[test]
    fn table_min_width_sums_columns_gaps_and_padding() {
        // Matches PR #624 staging diffs table columns (8 + 10.5 + 16 + 11.5 + 11 = 57rem),
        // 4 gaps of 0.75rem (3rem), and px_3p5 = 0.875rem per side (1.75rem) => 61.75rem.
        let staging_diffs = table_min_width(&[8.0, 10.5, 16.0, 11.5, 11.0], 0.75, 0.875);
        assert!((staging_diffs - 61.75).abs() < 1e-4);

        assert_eq!(table_min_width(&[], 0.75, 0.5), 1.0);
        assert_eq!(table_min_width(&[100.0], 8.0, 12.0), 124.0);
    }

    #[test]
    fn card_min_width_px_preserves_inner_content_width() {
        let card_w = card_min_width_px(320.0, 16.0, 1.0);
        assert_eq!(card_w, 354.0);
        assert_eq!(card_inner_width_px(card_w, 16.0, 1.0), 320.0);
    }

    #[test]
    fn agent_priority_tier_labels_reflect_pool_count() {
        let no_pool = agent_priority_tier_labels(0);
        assert_eq!(no_pool[0], (AgentPriorityTier::Global, "전역 기본".to_string()));
        assert_eq!(no_pool[1], (AgentPriorityTier::Repo, "레포 단일".to_string()));
        assert_eq!(no_pool[2], (AgentPriorityTier::Chat, "대화별 선택".to_string()));

        let with_pool = agent_priority_tier_labels(3);
        assert_eq!(with_pool[0], (AgentPriorityTier::Global, "전역 풀(3개)".to_string()));
    }

    #[test]
    fn format_countdown_mm_ss_pads_minutes_and_seconds() {
        assert_eq!(format_countdown_mm_ss(0), "00:00");
        assert_eq!(format_countdown_mm_ss(59), "00:59");
        assert_eq!(format_countdown_mm_ss(60), "01:00");
        assert_eq!(format_countdown_mm_ss(900), "15:00");
    }
}
