use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Global, Hsla, Pixels, SharedString, Window, WindowAppearance, px, rgb};
use tp_core::{ProfileColor, normalize_ui_scale_percent};

pub const BASE_REM_SIZE_PX: f32 = 16.0;

#[inline]
pub fn ui_scale_factor(percent: u16) -> f32 {
    normalize_ui_scale_percent(percent) as f32 / 100.0
}

#[inline]
pub fn rem_size_for_scale(percent: u16) -> Pixels {
    px(BASE_REM_SIZE_PX * ui_scale_factor(percent))
}

#[inline]
pub fn mono_font_size_for_scale(percent: u16) -> Pixels {
    px(13.0 * ui_scale_factor(percent))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub fn is_dark(self, appearance: WindowAppearance) -> bool {
        match self {
            Self::System => matches!(
                appearance,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorScale {
    pub s50: Hsla,
    pub s100: Hsla,
    pub s200: Hsla,
    pub s300: Hsla,
    pub s400: Hsla,
    pub s500: Hsla,
    pub s600: Hsla,
    pub s700: Hsla,
    pub s800: Hsla,
    pub s900: Hsla,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TpPalette {
    pub is_dark: bool,
    pub grey: ColorScale,
    pub primary_scale: ColorScale,
    pub secondary_scale: ColorScale,
    pub success: ColorScale,
    pub warning: ColorScale,
    pub danger: ColorScale,
    pub info: ColorScale,
    pub background: Hsla,
    pub surface: Hsla,
    pub primary: Hsla,
    pub secondary: Hsla,
    pub text_main: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub border: Hsla,
    pub white: Hsla,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProfileColorTokens {
    pub label: &'static str,
    pub dot: Hsla,
    pub dot_muted: Hsla,
    pub ring: Hsla,
    pub badge_bg: Hsla,
    pub badge_fg: Hsla,
}

#[derive(Debug, Clone)]
pub struct TpTypography {
    pub sans_family: SharedString,
    pub mono_family: SharedString,
    pub base: Pixels,
    pub mono: Pixels,
}

impl Default for TpTypography {
    fn default() -> Self {
        Self {
            sans_family: ".SystemUIFont".into(),
            mono_family: default_mono_font().into(),
            base: px(BASE_REM_SIZE_PX),
            mono: px(13.),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TpTheme {
    pub palette: TpPalette,
    pub typography: TpTypography,
}

impl Global for TpTheme {}

impl TpTheme {
    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }
}

#[inline]
pub fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

pub fn light_palette() -> TpPalette {
    TpPalette {
        is_dark: false,
        grey: ColorScale {
            s50: hex(0xf8fafe),
            s100: hex(0xf1f4f8),
            s200: hex(0xe4e6ea),
            s300: hex(0xd2d4d8),
            s400: hex(0xa2a5a8),
            s500: hex(0x727578),
            s600: hex(0x595b5e),
            s700: hex(0x434548),
            s800: hex(0x2c2e31),
            s900: hex(0x191b1d),
        },
        primary_scale: ColorScale {
            s50: hex(0xf3f6ff),
            s100: hex(0xe3eaff),
            s200: hex(0xcad7ff),
            s300: hex(0xaabdff),
            s400: hex(0x839af8),
            s500: hex(0x6076de),
            s600: hex(0x4e60c0),
            s700: hex(0x3f4e9e),
            s800: hex(0x313d7b),
            s900: hex(0x202955),
        },
        secondary_scale: ColorScale {
            s50: hex(0xfdf4fa),
            s100: hex(0xf9e4f3),
            s200: hex(0xf1cce8),
            s300: hex(0xe4add7),
            s400: hex(0xcf84bf),
            s500: hex(0xb05ea0),
            s600: hex(0x964a87),
            s700: hex(0x7b3c6f),
            s800: hex(0x602f56),
            s900: hex(0x421f3b),
        },
        success: ColorScale {
            s50: hex(0xf0faf3),
            s100: hex(0xdcf2e2),
            s200: hex(0xbce5c9),
            s300: hex(0x91d3a8),
            s400: hex(0x58b87e),
            s500: hex(0x129858),
            s600: hex(0x008046),
            s700: hex(0x006938),
            s800: hex(0x01522c),
            s900: hex(0x02381d),
        },
        warning: ColorScale {
            s50: hex(0xfdf5ed),
            s100: hex(0xfae8d4),
            s200: hex(0xf4d3ad),
            s300: hex(0xe9b67c),
            s400: hex(0xd69135),
            s500: hex(0xb86c00),
            s600: hex(0x9d5700),
            s700: hex(0x814700),
            s800: hex(0x643800),
            s900: hex(0x452500),
        },
        danger: ColorScale {
            s50: hex(0xfff3f3),
            s100: hex(0xffe2e2),
            s200: hex(0xffc8c8),
            s300: hex(0xfda5a7),
            s400: hex(0xef787e),
            s500: hex(0xd14c59),
            s600: hex(0xb33947),
            s700: hex(0x932d39),
            s800: hex(0x73242d),
            s900: hex(0x50181d),
        },
        info: ColorScale {
            s50: hex(0xeff8fe),
            s100: hex(0xd9effd),
            s200: hex(0xb7e0f9),
            s300: hex(0x8acaf0),
            s400: hex(0x4aade1),
            s500: hex(0x008bc5),
            s600: hex(0x0074a9),
            s700: hex(0x005f8b),
            s800: hex(0x004a6c),
            s900: hex(0x00324b),
        },
        background: hex(0xf8fafe),
        surface: hex(0xffffff),
        primary: hex(0x4e60c0),
        secondary: hex(0x7b3c6f),
        text_main: hex(0x191b1d),
        text_muted: hex(0x66696c),
        accent: hex(0x129858),
        border: hex(0xe4e6ea),
        white: hex(0xffffff),
    }
}

pub fn dark_palette() -> TpPalette {
    TpPalette {
        is_dark: true,
        grey: ColorScale {
            s50: hex(0x202225),
            s100: hex(0x2c2e31),
            s200: hex(0x434548),
            s300: hex(0x595b5e),
            s400: hex(0x727578),
            s500: hex(0xa2a5a8),
            s600: hex(0xd2d4d8),
            s700: hex(0xe4e6ea),
            s800: hex(0xf1f4f8),
            s900: hex(0xf8fafe),
        },
        primary_scale: ColorScale {
            s50: hex(0x202955),
            s100: hex(0x313d7b),
            s200: hex(0x3f4e9e),
            s300: hex(0x4e60c0),
            s400: hex(0x6076de),
            s500: hex(0x839af8),
            s600: hex(0xaabdff),
            s700: hex(0xcad7ff),
            s800: hex(0xe3eaff),
            s900: hex(0xf3f6ff),
        },
        secondary_scale: ColorScale {
            s50: hex(0x421f3b),
            s100: hex(0x602f56),
            s200: hex(0x7b3c6f),
            s300: hex(0x964a87),
            s400: hex(0xb05ea0),
            s500: hex(0xcf84bf),
            s600: hex(0xe4add7),
            s700: hex(0xf1cce8),
            s800: hex(0xf9e4f3),
            s900: hex(0xfdf4fa),
        },
        success: ColorScale {
            s50: hex(0x02381d),
            s100: hex(0x01522c),
            s200: hex(0x006938),
            s300: hex(0x008046),
            s400: hex(0x129858),
            s500: hex(0x58b87e),
            s600: hex(0x91d3a8),
            s700: hex(0xbce5c9),
            s800: hex(0xdcf2e2),
            s900: hex(0xf0faf3),
        },
        warning: ColorScale {
            s50: hex(0x452500),
            s100: hex(0x643800),
            s200: hex(0x814700),
            s300: hex(0x9d5700),
            s400: hex(0xb86c00),
            s500: hex(0xd69135),
            s600: hex(0xe9b67c),
            s700: hex(0xf4d3ad),
            s800: hex(0xfae8d4),
            s900: hex(0xfdf5ed),
        },
        danger: ColorScale {
            s50: hex(0x50181d),
            s100: hex(0x73242d),
            s200: hex(0x932d39),
            s300: hex(0xb33947),
            s400: hex(0xd14c59),
            s500: hex(0xef787e),
            s600: hex(0xfda5a7),
            s700: hex(0xffc8c8),
            s800: hex(0xffe2e2),
            s900: hex(0xfff3f3),
        },
        info: ColorScale {
            s50: hex(0x00324b),
            s100: hex(0x004a6c),
            s200: hex(0x005f8b),
            s300: hex(0x0074a9),
            s400: hex(0x008bc5),
            s500: hex(0x4aade1),
            s600: hex(0x8acaf0),
            s700: hex(0xb7e0f9),
            s800: hex(0xd9effd),
            s900: hex(0xeff8fe),
        },
        background: hex(0x141517),
        surface: hex(0x1b1d20),
        primary: hex(0x4e60c0),
        secondary: hex(0xcf84bf),
        text_main: hex(0xe4e6ea),
        text_muted: hex(0xa2a5a8),
        accent: hex(0x58b87e),
        border: hex(0x2c2e31),
        white: hex(0xffffff),
    }
}

pub const PROFILE_COLOR_ORDER: [ProfileColor; 6] = [
    ProfileColor::Primary,
    ProfileColor::Info,
    ProfileColor::Success,
    ProfileColor::Warning,
    ProfileColor::Secondary,
    ProfileColor::Danger,
];

pub fn profile_color_tokens(palette: &TpPalette, color: ProfileColor) -> ProfileColorTokens {
    match color {
        ProfileColor::Primary => ProfileColorTokens {
            label: "인디고",
            dot: palette.primary,
            dot_muted: palette.primary_scale.s200,
            ring: palette.primary_scale.s300,
            badge_bg: palette.primary_scale.s100,
            badge_fg: palette.primary_scale.s800,
        },
        ProfileColor::Info => ProfileColorTokens {
            label: "스카이",
            dot: palette.info.s500,
            dot_muted: palette.info.s200,
            ring: palette.info.s300,
            badge_bg: palette.info.s100,
            badge_fg: palette.info.s800,
        },
        ProfileColor::Success => ProfileColorTokens {
            label: "에메랄드",
            dot: palette.success.s500,
            dot_muted: palette.success.s200,
            ring: palette.success.s300,
            badge_bg: palette.success.s100,
            badge_fg: palette.success.s800,
        },
        ProfileColor::Warning => ProfileColorTokens {
            label: "앰버",
            dot: palette.warning.s500,
            dot_muted: palette.warning.s200,
            ring: palette.warning.s300,
            badge_bg: palette.warning.s100,
            badge_fg: palette.warning.s800,
        },
        ProfileColor::Secondary => ProfileColorTokens {
            label: "플럼",
            dot: palette.secondary,
            dot_muted: palette.secondary_scale.s200,
            ring: palette.secondary_scale.s300,
            badge_bg: palette.secondary_scale.s100,
            badge_fg: palette.secondary_scale.s800,
        },
        ProfileColor::Danger => ProfileColorTokens {
            label: "코랄",
            dot: palette.danger.s500,
            dot_muted: palette.danger.s200,
            ring: palette.danger.s300,
            badge_bg: palette.danger.s100,
            badge_fg: palette.danger.s800,
        },
    }
}

fn default_mono_font() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "DejaVu Sans Mono"
    }
}

fn resolve_typography(cx: &App) -> TpTypography {
    let installed = cx.text_system().all_font_names();
    let has_jakarta = installed
        .iter()
        .any(|name| name.eq_ignore_ascii_case("Plus Jakarta Sans"));
    let sans_family: SharedString = if has_jakarta {
        "Plus Jakarta Sans".into()
    } else {
        ".SystemUIFont".into()
    };
    let mono_family = ["Menlo", "JetBrains Mono", "DejaVu Sans Mono", "Consolas"]
        .into_iter()
        .find(|candidate| {
            installed
                .iter()
                .any(|name| name.eq_ignore_ascii_case(candidate))
        })
        .unwrap_or(".SystemUIFont")
        .into();

    TpTypography {
        sans_family,
        mono_family,
        ..TpTypography::default()
    }
}

pub fn apply_tp_theme(
    preference: ThemePreference,
    ui_scale_percent: u16,
    mut window: Option<&mut Window>,
    cx: &mut App,
) {
    let normalized_scale = normalize_ui_scale_percent(ui_scale_percent);
    let rem_size = rem_size_for_scale(normalized_scale);
    if let Some(w) = window.as_deref_mut() {
        w.set_rem_size(rem_size);
    }

    let appearance = window
        .as_ref()
        .map(|w| w.appearance())
        .unwrap_or_else(|| cx.window_appearance());
    let is_dark = preference.is_dark(appearance);
    let palette = if is_dark {
        dark_palette()
    } else {
        light_palette()
    };
    let mut typography = resolve_typography(cx);
    // Keep `Theme::font_size` aligned with the scaled 16px root rem size because
    // `gpui_component`'s `WindowStateHost::prepare` resets `window.rem_size` from
    // `cx.theme().font_size` on every frame.
    typography.base = rem_size;
    typography.mono = mono_font_size_for_scale(normalized_scale);
    let mode = if is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };

    // Switch base mode first so `Theme::update` colors are not overwritten by mode load.
    Theme::change(mode, None, cx);

    let sans_for_component = typography.sans_family.clone();
    let mono_for_component = typography.mono_family.clone();
    let font_size = typography.base;
    let mono_size = typography.mono;

    Theme::update(cx, move |theme| {
        theme.font_family = sans_for_component;
        theme.font_size = font_size;
        theme.mono_font_family = mono_for_component;
        theme.mono_font_size = mono_size;
        theme.radius = px(8.);
        theme.radius_lg = px(12.);

        let c = &mut theme.colors;
        c.background = palette.background;
        c.foreground = palette.text_main;
        c.muted = palette.grey.s100;
        c.muted_foreground = palette.text_muted;
        c.border = palette.border;
        c.input = palette.border;
        c.ring = palette.primary_scale.s300;
        c.caret = palette.text_main;

        c.primary = palette.primary;
        c.primary_hover = if palette.is_dark {
            palette.primary_scale.s400
        } else {
            palette.primary_scale.s500
        };
        c.primary_active = if palette.is_dark {
            palette.primary_scale.s200
        } else {
            palette.primary_scale.s700
        };
        c.primary_foreground = palette.white;
        c.button_primary = palette.primary;
        c.button_primary_hover = c.primary_hover;
        c.button_primary_active = c.primary_active;
        c.button_primary_foreground = palette.white;

        c.secondary = palette.grey.s100;
        c.secondary_hover = palette.grey.s200;
        c.secondary_active = palette.grey.s300;
        c.secondary_foreground = palette.text_main;
        c.button_secondary = palette.grey.s100;
        c.button_secondary_hover = palette.grey.s200;
        c.button_secondary_active = palette.grey.s300;
        c.button_secondary_foreground = palette.text_main;

        c.button = palette.surface;
        c.button_hover = palette.grey.s100;
        c.button_active = palette.grey.s200;
        c.button_foreground = palette.text_main;

        c.accent = palette.grey.s100;
        c.accent_foreground = palette.text_main;

        let solid_step = |scale: &ColorScale| {
            if palette.is_dark {
                (scale.s300, scale.s400, scale.s200)
            } else {
                (scale.s500, scale.s600, scale.s700)
            }
        };

        let (danger_bg, danger_hover, danger_active) = solid_step(&palette.danger);
        c.danger = danger_bg;
        c.danger_hover = danger_hover;
        c.danger_active = danger_active;
        c.danger_foreground = palette.white;
        c.button_danger = danger_bg;
        c.button_danger_hover = danger_hover;
        c.button_danger_active = danger_active;
        c.button_danger_foreground = palette.white;

        let (warning_bg, warning_hover, warning_active) = solid_step(&palette.warning);
        c.warning = warning_bg;
        c.warning_hover = warning_hover;
        c.warning_active = warning_active;
        c.warning_foreground = palette.white;
        c.button_warning = warning_bg;
        c.button_warning_hover = warning_hover;
        c.button_warning_active = warning_active;
        c.button_warning_foreground = palette.white;

        let (info_bg, info_hover, info_active) = solid_step(&palette.info);
        c.info = info_bg;
        c.info_hover = info_hover;
        c.info_active = info_active;
        c.info_foreground = palette.white;
        c.button_info = info_bg;
        c.button_info_hover = info_hover;
        c.button_info_active = info_active;
        c.button_info_foreground = palette.white;

        let (success_bg, success_hover, success_active) = solid_step(&palette.success);
        c.success = success_bg;
        c.success_hover = success_hover;
        c.success_active = success_active;
        c.success_foreground = palette.white;
        c.button_success = success_bg;
        c.button_success_hover = success_hover;
        c.button_success_active = success_active;
        c.button_success_foreground = palette.white;

        c.sidebar = palette.surface;
        c.sidebar_border = palette.border;
        c.sidebar_foreground = palette.text_main;
        c.sidebar_accent = palette.primary_scale.s50;
        c.sidebar_accent_foreground = palette.primary;
        c.sidebar_primary = palette.primary;
        c.sidebar_primary_foreground = palette.white;
        c.title_bar = palette.surface;
        c.title_bar_border = palette.border;

        c.popover = palette.surface;
        c.popover_foreground = palette.text_main;
        c.list = palette.surface;
        c.list_hover = palette.grey.s50;
        c.list_active = palette.primary_scale.s50;
        c.list_active_border = palette.primary_scale.s300;
        c.tab_bar = palette.grey.s100;
        c.tab_bar_segmented = palette.grey.s100;
        c.tab_active = palette.surface;
        c.tab_active_foreground = palette.text_main;
        c.tab_foreground = palette.text_muted;
        c.link = palette.primary;
        c.link_hover = palette.primary_scale.s500;
        c.link_active = palette.primary_scale.s700;
    });

    cx.set_global(TpTheme {
        palette,
        typography,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tp_core::DEFAULT_UI_SCALE_PERCENT;

    #[test]
    fn light_and_dark_palettes_match_tokens_css_and_dark_json() {
        let light = light_palette();
        assert!(!light.is_dark);
        assert_eq!(light.background, hex(0xf8fafe));
        assert_eq!(light.surface, hex(0xffffff));
        assert_eq!(light.primary, hex(0x4e60c0));
        assert_eq!(light.secondary, hex(0x7b3c6f));
        assert_eq!(light.text_main, hex(0x191b1d));
        assert_eq!(light.text_muted, hex(0x66696c));
        assert_eq!(light.accent, hex(0x129858));
        assert_eq!(light.border, hex(0xe4e6ea));
        assert_eq!(light.danger.s500, hex(0xd14c59));
        assert_eq!(light.warning.s500, hex(0xb86c00));
        assert_eq!(light.info.s500, hex(0x008bc5));

        let dark = dark_palette();
        assert!(dark.is_dark);
        assert_eq!(dark.background, hex(0x141517));
        assert_eq!(dark.surface, hex(0x1b1d20));
        assert_eq!(dark.primary, hex(0x4e60c0));
        assert_eq!(dark.secondary, hex(0xcf84bf));
        assert_eq!(dark.text_main, hex(0xe4e6ea));
        assert_eq!(dark.text_muted, hex(0xa2a5a8));
        assert_eq!(dark.accent, hex(0x58b87e));
        assert_eq!(dark.border, hex(0x2c2e31));
        assert_eq!(dark.danger.s500, hex(0xef787e));
        assert_eq!(dark.warning.s500, hex(0xd69135));
        assert_eq!(dark.info.s500, hex(0x4aade1));
    }

    #[test]
    fn profile_colors_cover_all_variants_distinctly() {
        let light = light_palette();
        let mut dots = Vec::new();
        for color in PROFILE_COLOR_ORDER {
            let tok = profile_color_tokens(&light, color);
            assert!(!tok.label.is_empty());
            assert!(!dots.contains(&tok.dot));
            dots.push(tok.dot);
        }
        assert_eq!(dots.len(), 6);
    }

    #[test]
    fn theme_preference_resolves_system_appearance() {
        assert!(!ThemePreference::System.is_dark(WindowAppearance::Light));
        assert!(ThemePreference::System.is_dark(WindowAppearance::Dark));
        assert!(ThemePreference::System.is_dark(WindowAppearance::VibrantDark));
        assert!(!ThemePreference::Light.is_dark(WindowAppearance::Dark));
        assert!(ThemePreference::Dark.is_dark(WindowAppearance::Light));
    }

    #[test]
    fn ui_scale_computes_expected_rem_sizes() {
        assert_eq!(TpTypography::default().base, px(BASE_REM_SIZE_PX));
        assert_eq!(rem_size_for_scale(DEFAULT_UI_SCALE_PERCENT), px(16.0));
        assert_eq!(rem_size_for_scale(90), px(14.4));
        assert_eq!(rem_size_for_scale(120), px(19.2));
        assert_eq!(rem_size_for_scale(140), px(22.4));
        assert_eq!(rem_size_for_scale(200), px(22.4));
        assert_eq!(rem_size_for_scale(50), px(14.4));
        assert_eq!(mono_font_size_for_scale(DEFAULT_UI_SCALE_PERCENT), px(13.0));
        assert_eq!(mono_font_size_for_scale(120), px(15.6));
    }
}
