use crate::theme::{TpPalette, TpTheme, profile_color_tokens};
use chrono::{DateTime, Utc};
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::{IconName, StyledExt as _, h_flex};
use gpui_kit::{
    AnyElement, ElementId, Hsla, IntoElement, ParentElement as _, Rems, StyleRefinement,
    Styled as _, div, prelude::FluentBuilder as _, rems,
};
use tp_core::ProfileColor;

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

pub fn send_shortcut_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd+Enter"
    } else {
        "Ctrl+Enter"
    }
}

pub fn paste_shortcut_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘V"
    } else {
        "Ctrl+V"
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
    fn paste_shortcut_label_matches_platform_modifier() {
        if cfg!(target_os = "macos") {
            assert_eq!(paste_shortcut_label(), "⌘V");
        } else {
            assert_eq!(paste_shortcut_label(), "Ctrl+V");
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
}
