use crate::shell::DesktopShell;
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{selectable_code_block, text_badge_size, text_secondary_size};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, rems,
};
use tp_core::{GuideSection, MarkdownSegment, ServerProfile, parse_guide_sections, parse_markdown_segments};

#[derive(Debug, Clone, Default)]
pub struct HelpViewState {
    pub markdown: Option<String>,
    pub sections: Vec<GuideSection>,
    pub selected_slug: Option<String>,
    pub show_all: bool,
    pub loading: bool,
    pub error: Option<String>,
}

impl HelpViewState {
    pub fn reset_for_profile_switch(&mut self) {
        *self = Self::default();
    }

    pub fn set_markdown(&mut self, text: String) {
        let sections = parse_guide_sections(&text);
        let slug_still_exists = self
            .selected_slug
            .as_deref()
            .is_some_and(|sel| sections.iter().any(|s| s.slug == sel));
        if !slug_still_exists {
            self.selected_slug = sections.first().map(|s| s.slug.clone());
        }
        self.sections = sections;
        self.markdown = Some(text);
        self.error = None;
    }
}

pub fn render_help_view(
    shell: &DesktopShell,
    _profile: Option<&ServerProfile>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let st = &shell.help_state;

    let header = h_flex()
        .w_full()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_xl()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("도움말"),
                )
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child("docs/guide.md (tp guide) 사용 설명서"),
                ),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("help-toggle-all")
                        .label(if st.show_all {
                            "주제별 보기"
                        } else {
                            "전체 문서 보기"
                        })
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.help_state.show_all = !this.help_state.show_all;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("help-refresh")
                        .icon(IconName::RefreshCw)
                        .label("새로고침")
                        .ghost()
                        .disabled(st.loading)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fetch_help_guide_data(cx);
                        })),
                ),
        );

    if let Some(err) = &st.error {
        return v_flex()
            .flex_1()
            .p_5()
            .gap_3()
            .child(header)
            .child(
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.danger.s300)
                    .bg(palette.danger.s50)
                    .p_4()
                    .text_sm()
                    .text_color(palette.danger.s700)
                    .child(format!("도움말을 불러오지 못했어요: {err}")),
            )
            .into_any_element();
    }

    if st.markdown.is_none() {
        return v_flex()
            .flex_1()
            .p_5()
            .gap_3()
            .child(header)
            .child(
                div()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("도움말을 불러오는 중…"),
            )
            .into_any_element();
    }

    // Left TOC
    let mut toc = v_flex()
        .id("help-toc-scroll")
        .w(rems(15.0))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .overflow_y_scrollbar()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_2p5()
        .gap_1()
        .child(
            div()
                .px_2()
                .py_1()
                .text_size(text_badge_size())
                .font_bold()
                .text_color(palette.text_muted)
                .child("목차"),
        );

    for sec in &st.sections {
        let active = !st.show_all && st.selected_slug.as_deref() == Some(sec.slug.as_str());
        let slug = sec.slug.clone();
        toc = toc.child(
            div()
                .id(SharedString::from(format!("help-toc-{}", sec.slug)))
                .cursor_pointer()
                .rounded_md()
                .px_2p5()
                .py_1p5()
                .when(active, |d| d.bg(palette.primary_scale.s100))
                .hover(|s| s.bg(palette.grey.s50))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.help_state.selected_slug = Some(slug.clone());
                    this.help_state.show_all = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .font_medium()
                        .text_color(if active {
                            palette.primary
                        } else {
                            palette.text_main
                        })
                        .truncate()
                        .child(sec.title.clone()),
                ),
        );
    }

    // Right Markdown Document Pane
    let mut doc_col = v_flex()
        .id("help-doc-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .min_h_0()
        .overflow_y_scrollbar()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_5()
        .gap_4();

    let copied_code_block_key = shell.copied_code_block.active_key();
    if st.show_all {
        for (sec_idx, sec) in st.sections.iter().enumerate() {
            doc_col = doc_col.child(render_guide_section_card(
                sec_idx,
                sec,
                &theme,
                copied_code_block_key,
                cx,
            ));
        }
    } else if let Some((sec_idx, active_sec)) = st
        .selected_slug
        .as_deref()
        .and_then(|slug| st.sections.iter().enumerate().find(|(_, s)| s.slug == slug))
        .or_else(|| st.sections.first().map(|s| (0, s)))
    {
        doc_col = doc_col.child(render_guide_section_card(
            sec_idx,
            active_sec,
            &theme,
            copied_code_block_key,
            cx,
        ));
    }

    v_flex()
        .flex_1()
        .size_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .p_5()
        .gap_4()
        .child(header)
        .child(
            h_flex()
                .items_stretch()
                .flex_1()
                .size_full()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .gap_4()
                .child(toc)
                .child(doc_col),
        )
        .into_any_element()
}

fn render_guide_section_card(
    sec_idx: usize,
    sec: &GuideSection,
    theme: &TpTheme,
    copied_code_block_key: Option<&str>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let mut col = v_flex()
        .w_full()
        .min_w_0()
        .gap_2p5()
        .child(
            div()
                .pb_2()
                .border_b_1()
                .border_color(palette.border)
                .text_lg()
                .font_bold()
                .text_color(palette.text_main)
                .child(sec.heading.clone()),
        );

    for (seg_idx, seg) in parse_markdown_segments(&sec.body).into_iter().enumerate() {
        match seg {
            MarkdownSegment::CodeBlock { language, code, .. } => {
                let lang_label = language
                    .filter(|l| !l.trim().is_empty())
                    .unwrap_or_else(|| "code".to_string());
                let copy_key = format!("help-code-{sec_idx}-{}-{seg_idx}", sec.slug);
                let is_copied = copied_code_block_key == Some(copy_key.as_str());
                let copy_text = code.clone();
                let copy_id: SharedString =
                    format!("help-code-copy-{sec_idx}-{}-{seg_idx}", sec.slug).into();
                let scroll_id: SharedString =
                    format!("help-code-body-{sec_idx}-{}-{seg_idx}", sec.slug).into();
                let text_id: SharedString =
                    format!("help-code-text-{sec_idx}-{}-{seg_idx}", sec.slug).into();
                col = col.child(
                    v_flex()
                        .w_full()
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
                                .gap_2()
                                .px_3()
                                .py_1p5()
                                .border_b_1()
                                .border_color(palette.border)
                                .bg(palette.grey.s50)
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(theme.typography.mono_family.clone())
                                        .text_size(rems(0.6875))
                                        .font_semibold()
                                        .text_color(palette.text_muted)
                                        .child(lang_label),
                                )
                                .child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .child(
                                            Button::new(copy_id)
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
                                .id(scroll_id)
                                .w_full()
                                .min_w_0()
                                .p_3()
                                .overflow_x_scrollbar()
                                .child(selectable_code_block(
                                    text_id,
                                    &code,
                                    theme,
                                    text_badge_size(),
                                )),
                        ),
                );
            }
            MarkdownSegment::Text(text) => {
                col = col.child(render_markdown_text_block(&text, palette));
            }
        }
    }

    col.into_any_element()
}

fn render_markdown_text_block(text: &str, palette: &TpPalette) -> AnyElement {
    let mut col = v_flex().w_full().gap_1p5();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(h3) = trimmed.strip_prefix("### ") {
            col = col.child(
                div()
                    .pt_2()
                    .text_sm()
                    .font_bold()
                    .text_color(palette.text_main)
                    .child(h3.to_string()),
            );
        } else if let Some(h1) = trimmed.strip_prefix("# ") {
            col = col.child(
                div()
                    .text_lg()
                    .font_bold()
                    .text_color(palette.text_main)
                    .child(h1.to_string()),
            );
        } else if let Some(quote) = trimmed.strip_prefix("> ") {
            col = col.child(
                div()
                    .border_l_2()
                    .border_color(palette.primary)
                    .pl_3()
                    .py_0p5()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child(quote.to_string()),
            );
        } else if let Some(bullet) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            col = col.child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .pl_2()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_main)
                    .child(div().text_color(palette.primary).child("•"))
                    .child(div().flex_1().child(bullet.to_string())),
            );
        } else if trimmed.starts_with('|') && trimmed.ends_with('|') {
            let is_sep = trimmed
                .chars()
                .all(|c| matches!(c, '|' | '-' | ':' | ' '));
            if !is_sep {
                let cells: Vec<&str> = trimmed
                    .trim_matches('|')
                    .split('|')
                    .map(str::trim)
                    .collect();
                let mut row = h_flex()
                    .w_full()
                    .gap_2()
                    .py_1()
                    .border_b_1()
                    .border_color(palette.border)
                    .text_size(text_badge_size())
                    .text_color(palette.text_main);
                for cell in cells {
                    row = row.child(div().flex_1().child(cell.to_string()));
                }
                col = col.child(row);
            }
        } else {
            col = col.child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_main)
                    .child(trimmed.to_string()),
            );
        }
    }
    col.into_any_element()
}
