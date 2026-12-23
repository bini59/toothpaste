use crate::context_menu::{TextInputTarget, with_text_input_context_menu};
use crate::shell::DesktopShell;
use crate::theme::TpTheme;
use crate::ui::{PillTone, pill_badge, text_badge_size, text_secondary_size};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{
    Disableable as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, px, rems,
};
use std::collections::{HashMap, HashSet};
use std::fmt;
use tp_core::{ClarifyBlock, ClarifySelectionState, format_clarify_answers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClarifyTarget {
    ProjectChat,
    GlobalChat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClarifyCardMode {
    /// Assistant message is the latest message and no turn is running.
    Active,
    /// Assistant message is the latest message, but a turn/send is currently in progress.
    Busy,
    /// A subsequent message already follows this assistant message.
    Completed,
    /// Archive / failed / otherwise non-interactive message.
    ReadOnly,
}

impl ClarifyCardMode {
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }

    pub const fn badge_meta(self) -> (&'static str, PillTone) {
        match self {
            Self::Active => ("확인 필요", PillTone::Primary),
            Self::Busy => ("응답 대기 중", PillTone::Info),
            Self::Completed => ("답변 완료", PillTone::Success),
            Self::ReadOnly => ("읽기 전용", PillTone::Neutral),
        }
    }
}

pub fn resolve_project_clarify_mode(
    is_last_message: bool,
    failed: bool,
    is_archive: bool,
    is_busy_or_sending: bool,
    can_send: bool,
) -> ClarifyCardMode {
    if is_archive || failed {
        return ClarifyCardMode::ReadOnly;
    }
    if !is_last_message {
        return ClarifyCardMode::Completed;
    }
    if is_busy_or_sending || !can_send {
        return ClarifyCardMode::Busy;
    }
    ClarifyCardMode::Active
}

pub fn resolve_global_clarify_mode(
    is_last_message: bool,
    failed: bool,
    is_busy_or_sending: bool,
) -> ClarifyCardMode {
    if failed {
        return ClarifyCardMode::ReadOnly;
    }
    if !is_last_message {
        return ClarifyCardMode::Completed;
    }
    if is_busy_or_sending {
        return ClarifyCardMode::Busy;
    }
    ClarifyCardMode::Active
}

#[derive(Default)]
pub struct ClarifyUiState {
    pub selections: HashMap<String, ClarifySelectionState>,
    pub custom_inputs: HashMap<(String, usize), (Entity<InputState>, Subscription)>,
    pub expanded_inactive: HashSet<String>,
}

impl fmt::Debug for ClarifyUiState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClarifyUiState")
            .field("selections", &self.selections)
            .field("custom_input_count", &self.custom_inputs.len())
            .field("expanded_inactive", &self.expanded_inactive)
            .finish()
    }
}

impl ClarifyUiState {
    pub fn reset(&mut self) {
        self.selections.clear();
        self.custom_inputs.clear();
        self.expanded_inactive.clear();
    }

    pub fn clear_custom_inputs(&mut self) {
        self.custom_inputs.clear();
    }

    pub fn selection_for(&self, card_key: &str, block: &ClarifyBlock) -> ClarifySelectionState {
        self.selections
            .get(card_key)
            .cloned()
            .unwrap_or_else(|| block.initial_selection())
    }

    pub fn select_option(
        &mut self,
        card_key: &str,
        block: &ClarifyBlock,
        q_idx: usize,
        opt_idx: usize,
    ) {
        let sel = self
            .selections
            .entry(card_key.to_string())
            .or_insert_with(|| block.initial_selection());
        sel.select_option(block, q_idx, opt_idx);
    }

    pub fn toggle_custom(&mut self, card_key: &str, block: &ClarifyBlock, q_idx: usize) -> bool {
        let sel = self
            .selections
            .entry(card_key.to_string())
            .or_insert_with(|| block.initial_selection());
        sel.toggle_custom(block, q_idx);
        sel.answers.get(q_idx).is_some_and(|a| a.use_custom)
    }

    pub fn set_custom_text(
        &mut self,
        card_key: &str,
        block: &ClarifyBlock,
        q_idx: usize,
        text: String,
    ) {
        let sel = self
            .selections
            .entry(card_key.to_string())
            .or_insert_with(|| block.initial_selection());
        sel.set_custom_text(block, q_idx, text);
    }

    pub fn toggle_expanded_inactive(&mut self, card_key: &str) {
        if !self.expanded_inactive.remove(card_key) {
            self.expanded_inactive.insert(card_key.to_string());
        }
    }

    pub fn is_expanded_inactive(&self, card_key: &str) -> bool {
        self.expanded_inactive.contains(card_key)
    }

    pub fn custom_input(&self, card_key: &str, q_idx: usize) -> Option<&Entity<InputState>> {
        self.custom_inputs
            .get(&(card_key.to_string(), q_idx))
            .map(|(ent, _)| ent)
    }
}

// ---------------------------------------------------------------------------
// DesktopShell interaction handlers
// ---------------------------------------------------------------------------

impl DesktopShell {
    pub(crate) fn clarify_ui_mut(&mut self, target: ClarifyTarget) -> &mut ClarifyUiState {
        match target {
            ClarifyTarget::ProjectChat => &mut self.chat_state.clarify_ui,
            ClarifyTarget::GlobalChat => &mut self.global_chat_state.clarify_ui,
        }
    }

    pub(crate) fn clarify_select_option(
        &mut self,
        target: ClarifyTarget,
        card_key: String,
        block: ClarifyBlock,
        q_idx: usize,
        opt_idx: usize,
        cx: &mut Context<Self>,
    ) {
        self.clarify_ui_mut(target)
            .select_option(&card_key, &block, q_idx, opt_idx);
        cx.notify();
    }

    pub(crate) fn clarify_toggle_custom(
        &mut self,
        target: ClarifyTarget,
        card_key: String,
        block: ClarifyBlock,
        q_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now_custom = self
            .clarify_ui_mut(target)
            .toggle_custom(&card_key, &block, q_idx);
        if now_custom {
            let existing_text = self
                .clarify_ui_mut(target)
                .selection_for(&card_key, &block)
                .answers
                .get(q_idx)
                .map(|a| a.custom_text.clone())
                .unwrap_or_default();
            let input_key = (card_key.clone(), q_idx);
            let existing_entity = self
                .clarify_ui_mut(target)
                .custom_inputs
                .get(&input_key)
                .map(|(ent, _)| ent.clone());
            let input_entity = if let Some(ent) = existing_entity {
                ent
            } else {
                let initial_val = existing_text;
                let input = cx.new(|cx| {
                    let mut st = InputState::new(window, cx)
                        .placeholder("직접 답변을 입력하세요…")
                        .context_menu(false);
                    if !initial_val.is_empty() {
                        st.set_value(initial_val.clone(), window, cx);
                    }
                    st
                });
                let key_for_sub = card_key.clone();
                let block_for_sub = block.clone();
                let sub = cx.subscribe_in(
                    &input,
                    window,
                    move |this: &mut DesktopShell, ent, ev: &InputEvent, window, cx| match ev {
                        InputEvent::Change => {
                            let val = ent.read(cx).value().to_string();
                            this.clarify_ui_mut(target).set_custom_text(
                                &key_for_sub,
                                &block_for_sub,
                                q_idx,
                                val,
                            );
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } if block_for_sub.questions.len() == 1 => {
                            this.clarify_submit_selection(
                                target,
                                key_for_sub.clone(),
                                block_for_sub.clone(),
                                window,
                                cx,
                            );
                        }
                        _ => {}
                    },
                );
                self.clarify_ui_mut(target)
                    .custom_inputs
                    .insert(input_key, (input.clone(), sub));
                input
            };
            input_entity.update(cx, |inp, cx| inp.focus(window, cx));
        }
        cx.notify();
    }

    pub(crate) fn clarify_toggle_inactive_expand(
        &mut self,
        target: ClarifyTarget,
        card_key: String,
        cx: &mut Context<Self>,
    ) {
        self.clarify_ui_mut(target)
            .toggle_expanded_inactive(&card_key);
        cx.notify();
    }

    fn is_clarify_card_active_for_target(&self, target: ClarifyTarget, card_key: &str) -> bool {
        match target {
            ClarifyTarget::ProjectChat => self.chat_state.is_active_clarify_card_key(card_key),
            ClarifyTarget::GlobalChat => {
                self.global_chat_state.is_active_clarify_card_key(card_key)
            }
        }
    }

    pub(crate) fn clarify_submit_selection(
        &mut self,
        target: ClarifyTarget,
        card_key: String,
        block: ClarifyBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_clarify_card_active_for_target(target, &card_key) {
            return;
        }
        let selection = self.clarify_ui_mut(target).selection_for(&card_key, &block);
        let Some(formatted) = format_clarify_answers(&block, &selection) else {
            return;
        };
        self.send_clarify_answer_text(target, formatted, window, cx);
    }

    pub(crate) fn clarify_submit_recommended(
        &mut self,
        target: ClarifyTarget,
        card_key: String,
        block: ClarifyBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_clarify_card_active_for_target(target, &card_key) {
            return;
        }
        let Some(formatted) = block.format_recommended_answers() else {
            return;
        };
        self.send_clarify_answer_text(target, formatted, window, cx);
    }

    fn send_clarify_answer_text(
        &mut self,
        target: ClarifyTarget,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            ClarifyTarget::ProjectChat => {
                self.send_project_chat_clarify_answer(text, window, cx);
            }
            ClarifyTarget::GlobalChat => {
                self.send_global_chat_clarify_answer(text, window, cx);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

pub fn render_clarify_pending_card(theme: &TpTheme) -> AnyElement {
    let palette = theme.palette;
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_2()
        .rounded_xl()
        .border_1()
        .border_color(palette.info.s200)
        .bg(palette.info.s50)
        .px_3p5()
        .py_2p5()
        .child(pill_badge("확인 질문", PillTone::Info, &palette, None))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(text_secondary_size())
                .text_color(palette.info.s800)
                .child("확인 질문 카드를 준비하고 있어요…"),
        )
        .into_any_element()
}

pub fn render_clarify_card(
    target: ClarifyTarget,
    card_key: &str,
    block: &ClarifyBlock,
    mode: ClarifyCardMode,
    ui: &ClarifyUiState,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let is_active = mode.is_active();
    let (badge_label, badge_tone) = mode.badge_meta();

    if !is_active {
        return render_inactive_clarify_card(
            target,
            card_key,
            block,
            badge_label,
            badge_tone,
            ui.is_expanded_inactive(card_key),
            theme,
            cx,
        );
    }

    let selection = ui.selection_for(card_key, block);
    let answered_count = selection.answered_count(block);
    let total_questions = block.questions.len();
    let is_complete = selection.is_complete(block);
    let has_all_recommended = block.has_all_recommended();

    let mut card = v_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .rounded_xl()
        .border_1()
        .border_color(palette.primary_scale.s200)
        .bg(palette.background)
        .p_3p5()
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
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(pill_badge(badge_label, badge_tone, &palette, None))
                        .child(
                            div()
                                .min_w_0()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(block.title.clone()),
                        ),
                )
                .when(total_questions > 1, |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .text_size(text_badge_size())
                            .font_medium()
                            .text_color(if is_complete {
                                palette.primary
                            } else {
                                palette.text_muted
                            })
                            .child(format!("{answered_count}/{total_questions} 선택")),
                    )
                }),
        );

    for (q_idx, q) in block.questions.iter().enumerate() {
        let q_sel = selection.answers.get(q_idx);
        let selected_opts = q_sel.map(|a| a.selected_options.as_slice()).unwrap_or(&[]);
        let use_custom = q_sel.is_some_and(|a| a.use_custom);

        let q_heading = if total_questions > 1 {
            format!("{}. {}", q_idx + 1, q.question)
        } else {
            q.question.clone()
        };

        let mut q_section = v_flex().w_full().min_w_0().gap_1p5().child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .flex_wrap()
                .gap_1p5()
                .child(
                    div()
                        .min_w_0()
                        .text_size(text_secondary_size())
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child(q_heading),
                )
                .when(q.multi, |row| {
                    row.child(pill_badge("복수 선택", PillTone::Neutral, &palette, None))
                }),
        );

        let mut opts_col = v_flex().w_full().min_w_0().gap_1p5();
        for (o_idx, opt) in q.options.iter().enumerate() {
            let is_selected = selected_opts.contains(&o_idx);
            let elem_id: SharedString = format!("clarify-{card_key}-q{q_idx}-o{o_idx}").into();
            let key_click = card_key.to_string();
            let block_click = block.clone();

            let indicator = render_choice_indicator(q.multi, is_selected, theme);

            let opt_row = h_flex()
                .id(elem_id)
                .w_full()
                .min_w_0()
                .items_start()
                .gap_2p5()
                .rounded_lg()
                .border_1()
                .px_3()
                .py_2()
                .cursor_pointer()
                .border_color(if is_selected {
                    palette.primary
                } else {
                    palette.border
                })
                .bg(if is_selected {
                    palette.primary_scale.s50
                } else {
                    palette.surface
                })
                .hover(|s| {
                    if is_selected {
                        s
                    } else {
                        s.border_color(palette.primary_scale.s300)
                            .bg(palette.grey.s50)
                    }
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.clarify_select_option(
                        target,
                        key_click.clone(),
                        block_click.clone(),
                        q_idx,
                        o_idx,
                        cx,
                    );
                }))
                .child(div().pt(px(2.0)).flex_shrink_0().child(indicator))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .flex_wrap()
                                .gap_1p5()
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(text_secondary_size())
                                        .when(is_selected, |d| d.font_semibold())
                                        .when(!is_selected, |d| d.font_medium())
                                        .text_color(palette.text_main)
                                        .child(opt.label.clone()),
                                )
                                .when(opt.recommended, |row| {
                                    row.child(pill_badge("추천", PillTone::Info, &palette, None))
                                }),
                        )
                        .when_some(opt.description.as_ref(), |col, desc| {
                            col.child(
                                div()
                                    .min_w_0()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child(desc.clone()),
                            )
                        }),
                );

            opts_col = opts_col.child(opt_row);
        }

        if q.allow_custom {
            let elem_id: SharedString = format!("clarify-{card_key}-q{q_idx}-custom").into();
            let key_click = card_key.to_string();
            let block_click = block.clone();
            let indicator = render_choice_indicator(q.multi, use_custom, theme);
            let custom_input = ui.custom_input(card_key, q_idx);

            let mut custom_box = v_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .rounded_lg()
                .border_1()
                .px_3()
                .py_2()
                .border_color(if use_custom {
                    palette.primary
                } else {
                    palette.border
                })
                .bg(if use_custom {
                    palette.primary_scale.s50
                } else {
                    palette.surface
                })
                .child(
                    h_flex()
                        .id(elem_id)
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap_2p5()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.clarify_toggle_custom(
                                target,
                                key_click.clone(),
                                block_click.clone(),
                                q_idx,
                                window,
                                cx,
                            );
                        }))
                        .child(div().flex_shrink_0().child(indicator))
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .when(use_custom, |d| d.font_semibold())
                                .when(!use_custom, |d| d.font_medium())
                                .text_color(palette.text_main)
                                .child("직접 입력"),
                        )
                        .when(!use_custom, |row| {
                            row.child(
                                div()
                                    .text_size(text_badge_size())
                                    .text_color(palette.text_muted)
                                    .child("원하는 답변을 직접 작성"),
                            )
                        }),
                );

            if use_custom
                && let Some(input_entity) = custom_input
            {
                let custom_empty = q_sel.is_none_or(|a| a.custom_text.trim().is_empty());
                custom_box = custom_box
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .pl_6()
                            .child(with_text_input_context_menu(
                                TextInputTarget::ClarifyCustom {
                                    target,
                                    card_key: card_key.to_string(),
                                    q_idx,
                                },
                                Input::new(input_entity),
                                cx,
                            )),
                    )
                    .when(q.multi && custom_empty, |box_el| {
                        box_el.child(
                            div()
                                .pl_6()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child("직접 입력 내용을 작성하거나 체크를 해제해 주세요"),
                        )
                    });
            }

            opts_col = opts_col.child(custom_box);
        }

        q_section = q_section.child(opts_col);
        card = card.child(q_section);
    }

    let send_btn_id: SharedString = format!("clarify-{card_key}-submit").into();
    let rec_btn_id: SharedString = format!("clarify-{card_key}-recommended").into();
    let key_submit = card_key.to_string();
    let key_rec = card_key.to_string();
    let block_submit = block.clone();
    let block_rec = block.clone();

    let footer = h_flex()
        .w_full()
        .min_w_0()
        .justify_between()
        .items_center()
        .flex_wrap()
        .gap_2()
        .pt_2()
        .border_t_1()
        .border_color(palette.border)
        .child(
            div()
                .text_size(text_badge_size())
                .text_color(palette.text_muted)
                .child("또는 아래 입력창에 직접 답변을 보낼 수 있어요"),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .flex_wrap()
                .gap_2()
                .when(has_all_recommended, |row| {
                    row.child(
                        Button::new(rec_btn_id)
                            .secondary()
                            .small()
                            .icon(IconName::Check)
                            .label("추천대로 진행")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.clarify_submit_recommended(
                                    target,
                                    key_rec.clone(),
                                    block_rec.clone(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                })
                .child(
                    Button::new(send_btn_id)
                        .primary()
                        .small()
                        .icon(IconName::ArrowUp)
                        .disabled(!is_complete)
                        .label("답변 보내기")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.clarify_submit_selection(
                                target,
                                key_submit.clone(),
                                block_submit.clone(),
                                window,
                                cx,
                            );
                        })),
                ),
        );

    card = card.child(footer);
    card.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_inactive_clarify_card(
    target: ClarifyTarget,
    card_key: &str,
    block: &ClarifyBlock,
    badge_label: &'static str,
    badge_tone: PillTone,
    expanded: bool,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let total_questions = block.questions.len();
    let summary_text = match block.questions.first() {
        Some(first) if total_questions > 1 => {
            format!("{} 외 {}건", first.question, total_questions - 1)
        }
        Some(first) => first.question.clone(),
        None => String::new(),
    };
    let toggle_id: SharedString = format!("clarify-{card_key}-toggle-readonly").into();
    let key_toggle = card_key.to_string();

    let mut card = v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.grey.s50)
        .px_3p5()
        .py_2p5()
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
                        .items_center()
                        .flex_wrap()
                        .gap_1p5()
                        .child(pill_badge(badge_label, badge_tone, &palette, None))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(text_secondary_size())
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(block.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(text_badge_size())
                                .text_color(palette.text_muted)
                                .child(format!("질문 {total_questions}개")),
                        ),
                )
                .child(
                    Button::new(toggle_id)
                        .ghost()
                        .xsmall()
                        .label(if expanded { "접기" } else { "질문 보기" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.clarify_toggle_inactive_expand(target, key_toggle.clone(), cx);
                        })),
                ),
        );

    if !expanded {
        if !summary_text.is_empty() {
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child(summary_text),
            );
        }
        return card.into_any_element();
    }

    let mut details = v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .pt_1()
        .border_t_1()
        .border_color(palette.border);

    for (q_idx, q) in block.questions.iter().enumerate() {
        let q_heading = if total_questions > 1 {
            format!("{}. {}", q_idx + 1, q.question)
        } else {
            q.question.clone()
        };
        let opts_chips = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap_1p5()
            .children(q.options.iter().map(|opt| {
                h_flex()
                    .items_center()
                    .gap_1()
                    .rounded_md()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .px_2()
                    .py_0p5()
                    .text_size(text_badge_size())
                    .text_color(palette.text_muted)
                    .child(opt.label.clone())
                    .when(opt.recommended, |row| {
                        row.child(
                            div()
                                .text_color(palette.info.s700)
                                .font_semibold()
                                .child("추천"),
                        )
                    })
            }))
            .when(q.allow_custom, |row| {
                row.child(
                    div()
                        .rounded_md()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .px_2()
                        .py_0p5()
                        .text_size(text_badge_size())
                        .text_color(palette.text_muted)
                        .child("직접 입력"),
                )
            });

        details = details.child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .text_size(text_badge_size())
                        .font_medium()
                        .text_color(palette.text_main)
                        .child(q_heading),
                )
                .child(opts_chips),
        );
    }

    card = card.child(details);
    card.into_any_element()
}

fn render_choice_indicator(multi: bool, selected: bool, theme: &TpTheme) -> AnyElement {
    let palette = theme.palette;
    if multi {
        div()
            .size(rems(0.95))
            .rounded_sm()
            .border_1()
            .border_color(if selected {
                palette.primary
            } else {
                palette.grey.s400
            })
            .bg(if selected {
                palette.primary
            } else {
                palette.surface
            })
            .flex()
            .items_center()
            .justify_center()
            .when(selected, |el| {
                el.child(
                    Icon::new(IconName::Check)
                        .size(rems(0.68))
                        .text_color(palette.white),
                )
            })
            .into_any_element()
    } else {
        div()
            .size(rems(0.95))
            .rounded_full()
            .border_1()
            .border_color(if selected {
                palette.primary
            } else {
                palette.grey.s400
            })
            .bg(palette.surface)
            .flex()
            .items_center()
            .justify_center()
            .when(selected, |el| {
                el.child(div().size(rems(0.45)).rounded_full().bg(palette.primary))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tp_core::parse_clarify_object;

    fn sample_block() -> ClarifyBlock {
        parse_clarify_object(&json!({
            "title": "진행 전 확인",
            "questions": [
                {
                    "id": "q1",
                    "question": "언어를 선택해 주세요",
                    "multi": false,
                    "allow_custom": true,
                    "options": [
                        { "label": "Rust", "recommended": true },
                        { "label": "Python" }
                    ]
                },
                {
                    "id": "q2",
                    "question": "옵션을 선택해 주세요",
                    "multi": true,
                    "allow_custom": true,
                    "options": [
                        { "label": "테스트", "recommended": true },
                        { "label": "문서" }
                    ]
                }
            ]
        }))
        .unwrap()
    }

    #[test]
    fn mode_resolution_enforces_active_busy_completed_and_readonly_rules() {
        // Project chat
        assert_eq!(
            resolve_project_clarify_mode(true, false, false, false, true),
            ClarifyCardMode::Active
        );
        assert_eq!(
            resolve_project_clarify_mode(false, false, false, false, true),
            ClarifyCardMode::Completed
        );
        assert_eq!(
            resolve_project_clarify_mode(true, false, false, true, true),
            ClarifyCardMode::Busy
        );
        assert_eq!(
            resolve_project_clarify_mode(true, false, false, false, false),
            ClarifyCardMode::Busy
        );
        assert_eq!(
            resolve_project_clarify_mode(true, false, true, false, false),
            ClarifyCardMode::ReadOnly
        );
        assert_eq!(
            resolve_project_clarify_mode(true, true, false, false, true),
            ClarifyCardMode::ReadOnly
        );

        // Global chat
        assert_eq!(
            resolve_global_clarify_mode(true, false, false),
            ClarifyCardMode::Active
        );
        assert_eq!(
            resolve_global_clarify_mode(false, false, false),
            ClarifyCardMode::Completed
        );
        assert_eq!(
            resolve_global_clarify_mode(true, false, true),
            ClarifyCardMode::Busy
        );
        assert_eq!(
            resolve_global_clarify_mode(true, true, false),
            ClarifyCardMode::ReadOnly
        );
    }

    #[test]
    fn clarify_ui_state_tracks_selection_custom_text_and_inactive_expansion() {
        let block = sample_block();
        let key = "project:c1:42:0";
        let mut ui = ClarifyUiState::default();

        // Defaults pre-select recommended options
        let initial = ui.selection_for(key, &block);
        assert!(initial.is_complete(&block));
        assert_eq!(
            format_clarify_answers(&block, &initial).as_deref(),
            Some("- 언어를 선택해 주세요: Rust\n- 옵션을 선택해 주세요: 테스트")
        );

        // Select second option on Q1 and toggle custom on Q2
        ui.select_option(key, &block, 0, 1);
        assert!(ui.toggle_custom(key, &block, 1));
        assert!(!ui.selection_for(key, &block).is_complete(&block));
        ui.set_custom_text(key, &block, 1, "CI".to_string());
        let updated = ui.selection_for(key, &block);
        assert!(updated.is_complete(&block));
        assert_eq!(
            format_clarify_answers(&block, &updated).as_deref(),
            Some("- 언어를 선택해 주세요: Python\n- 옵션을 선택해 주세요: 테스트, CI")
        );

        // Inactive card expand/collapse & profile reset
        assert!(!ui.is_expanded_inactive(key));
        ui.toggle_expanded_inactive(key);
        assert!(ui.is_expanded_inactive(key));
        ui.reset();
        assert!(!ui.is_expanded_inactive(key));
        assert!(ui.selections.is_empty());
    }
}
