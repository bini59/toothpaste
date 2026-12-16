use crate::theme::{TpPalette, profile_color_tokens};
use chrono::{DateTime, Utc};
use gpui_kit::component::{IconName, StyledExt as _, h_flex};
use gpui_kit::{
    AnyElement, Hsla, IntoElement, ParentElement as _, Rems, Styled as _, div,
    prelude::FluentBuilder as _, rems,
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
}
