use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    App, Global, Hsla, Pixels, Rgba, SharedString, Window, WindowAppearance, px, rgb,
};
use tp_core::{ProfileColor, ThemeEntry, normalize_ui_scale_percent};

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

    pub fn from_theme_id(id: Option<&str>) -> Self {
        match id.map(str::trim) {
            Some("light") => Self::Light,
            Some("dark") => Self::Dark,
            _ => Self::System,
        }
    }

    pub fn as_theme_id(self) -> Option<&'static str> {
        match self {
            Self::System => None,
            Self::Light => Some("light"),
            Self::Dark => Some("dark"),
        }
    }
}

/// Parse a CSS hex color (`#rgb`, `#rrggbb`, or `#rrggbbaa`) into `Hsla`.
/// Returns `None` for any invalid or non-hex string.
pub fn parse_hex_color(raw: &str) -> Option<Hsla> {
    let s = raw.trim();
    let hex = s.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => {
            let mut it = hex.chars();
            let r = it.next()?.to_digit(16)? as u8;
            let g = it.next()?.to_digit(16)? as u8;
            let b = it.next()?.to_digit(16)? as u8;
            let val =
                (((r << 4) | r) as u32) << 16 | (((g << 4) | g) as u32) << 8 | ((b << 4) | b) as u32;
            Some(rgb(val).into())
        }
        6 => {
            let val = u32::from_str_radix(hex, 16).ok()?;
            Some(rgb(val).into())
        }
        8 => {
            let val = u32::from_str_radix(hex, 16).ok()?;
            let r = ((val >> 24) & 0xff) as f32 / 255.0;
            let g = ((val >> 16) & 0xff) as f32 / 255.0;
            let b = ((val >> 8) & 0xff) as f32 / 255.0;
            let a = (val & 0xff) as f32 / 255.0;
            Some(Rgba { r, g, b, a }.into())
        }
        _ => None,
    }
}

fn apply_scale_token(scale: &mut ColorScale, step: &str, color: Hsla) -> bool {
    match step {
        "50" => scale.s50 = color,
        "100" => scale.s100 = color,
        "200" => scale.s200 = color,
        "300" => scale.s300 = color,
        "400" => scale.s400 = color,
        "500" => scale.s500 = color,
        "600" => scale.s600 = color,
        "700" => scale.s700 = color,
        "800" => scale.s800 = color,
        "900" => scale.s900 = color,
        _ => return false,
    }
    true
}

/// Build a `TpPalette` from a server `ThemeEntry`, overlaying parsed hex tokens
/// on top of the entry's base (`light` or `dark`) palette.
/// Unknown or malformed tokens are safely ignored.
pub fn palette_from_theme(theme: &ThemeEntry) -> TpPalette {
    let mut palette = if theme.is_dark_base() {
        dark_palette()
    } else {
        light_palette()
    };

    for (raw_key, raw_val) in &theme.tokens {
        let key = raw_key.trim().strip_prefix("--").unwrap_or(raw_key.trim());
        let Some(color) = parse_hex_color(raw_val) else {
            continue;
        };
        match key {
            "color-background" => palette.background = color,
            "color-surface" => palette.surface = color,
            "color-primary" => palette.primary = color,
            "color-secondary" => palette.secondary = color,
            "color-text-main" => palette.text_main = color,
            "color-text-muted" => palette.text_muted = color,
            "color-accent" => palette.accent = color,
            "color-border" => palette.border = color,
            other => {
                if let Some(step) = other.strip_prefix("color-grey-") {
                    apply_scale_token(&mut palette.grey, step, color);
                } else if let Some(step) = other.strip_prefix("color-primary-") {
                    apply_scale_token(&mut palette.primary_scale, step, color);
                } else if let Some(step) = other.strip_prefix("color-secondary-") {
                    apply_scale_token(&mut palette.secondary_scale, step, color);
                } else if let Some(step) = other.strip_prefix("color-success-") {
                    apply_scale_token(&mut palette.success, step, color);
                } else if let Some(step) = other.strip_prefix("color-warning-") {
                    apply_scale_token(&mut palette.warning, step, color);
                } else if let Some(step) = other.strip_prefix("color-danger-") {
                    apply_scale_token(&mut palette.danger, step, color);
                } else if let Some(step) = other.strip_prefix("color-info-") {
                    apply_scale_token(&mut palette.info, step, color);
                }
            }
        }
    }

    palette
}

pub fn resolve_active_palette(
    preference: ThemePreference,
    appearance: WindowAppearance,
    custom_theme: Option<&ThemeEntry>,
) -> TpPalette {
    if let Some(entry) = custom_theme.filter(|t| t.ok) {
        return palette_from_theme(entry);
    }
    if preference.is_dark(appearance) {
        dark_palette()
    } else {
        light_palette()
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

#[inline]
fn f32_canonical_bits(v: f32) -> u32 {
    if v.is_nan() {
        0x7fc0_0000
    } else if v == 0.0 {
        0
    } else {
        v.to_bits()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct HslaBits([u32; 4]);

impl From<Hsla> for HslaBits {
    fn from(c: Hsla) -> Self {
        Self([
            f32_canonical_bits(c.h),
            f32_canonical_bits(c.s),
            f32_canonical_bits(c.l),
            f32_canonical_bits(c.a),
        ])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ColorScaleFingerprint {
    s50: HslaBits,
    s100: HslaBits,
    s200: HslaBits,
    s300: HslaBits,
    s400: HslaBits,
    s500: HslaBits,
    s600: HslaBits,
    s700: HslaBits,
    s800: HslaBits,
    s900: HslaBits,
}

impl From<ColorScale> for ColorScaleFingerprint {
    fn from(scale: ColorScale) -> Self {
        let ColorScale {
            s50,
            s100,
            s200,
            s300,
            s400,
            s500,
            s600,
            s700,
            s800,
            s900,
        } = scale;
        Self {
            s50: s50.into(),
            s100: s100.into(),
            s200: s200.into(),
            s300: s300.into(),
            s400: s400.into(),
            s500: s500.into(),
            s600: s600.into(),
            s700: s700.into(),
            s800: s800.into(),
            s900: s900.into(),
        }
    }
}

/// Deterministic, collision-free `Eq + Hash` fingerprint over every field of `TpPalette`.
///
/// Use this in `RenderImage` / canvas cache keys instead of `is_dark: bool` so switching
/// between custom themes with the same light/dark polarity invalidates cached textures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TpPaletteFingerprint {
    is_dark: bool,
    grey: ColorScaleFingerprint,
    primary_scale: ColorScaleFingerprint,
    secondary_scale: ColorScaleFingerprint,
    success: ColorScaleFingerprint,
    warning: ColorScaleFingerprint,
    danger: ColorScaleFingerprint,
    info: ColorScaleFingerprint,
    background: HslaBits,
    surface: HslaBits,
    primary: HslaBits,
    secondary: HslaBits,
    text_main: HslaBits,
    text_muted: HslaBits,
    accent: HslaBits,
    border: HslaBits,
    white: HslaBits,
}

impl TpPalette {
    /// Compute an exact `Eq + Hash` fingerprint covering polarity, all color scales, and tokens.
    pub fn fingerprint(&self) -> TpPaletteFingerprint {
        let TpPalette {
            is_dark,
            grey,
            primary_scale,
            secondary_scale,
            success,
            warning,
            danger,
            info,
            background,
            surface,
            primary,
            secondary,
            text_main,
            text_muted,
            accent,
            border,
            white,
        } = *self;
        TpPaletteFingerprint {
            is_dark,
            grey: grey.into(),
            primary_scale: primary_scale.into(),
            secondary_scale: secondary_scale.into(),
            success: success.into(),
            warning: warning.into(),
            danger: danger.into(),
            info: info.into(),
            background: background.into(),
            surface: surface.into(),
            primary: primary.into(),
            secondary: secondary.into(),
            text_main: text_main.into(),
            text_muted: text_muted.into(),
            accent: accent.into(),
            border: border.into(),
            white: white.into(),
        }
    }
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
    window: Option<&mut Window>,
    cx: &mut App,
) {
    apply_tp_theme_with_custom(preference, None, ui_scale_percent, window, cx);
}

pub fn apply_tp_theme_with_custom(
    preference: ThemePreference,
    custom_theme: Option<&ThemeEntry>,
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
    let palette = resolve_active_palette(preference, appearance, custom_theme);
    let is_dark = palette.is_dark;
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

    #[test]
    fn parse_hex_color_supports_rgb_rrggbb_rrggbbaa_and_rejects_invalid() {
        assert_eq!(parse_hex_color("#4e60c0"), Some(hex(0x4e60c0)));
        assert_eq!(parse_hex_color("  #4E60C0  "), Some(hex(0x4e60c0)));
        assert_eq!(parse_hex_color("#abc"), Some(hex(0xaabbcc)));
        let rgba = parse_hex_color("#ff000080").expect("8-digit hex");
        assert!((rgba.a - (0x80 as f32 / 255.0)).abs() < 0.01);

        assert_eq!(parse_hex_color(""), None);
        assert_eq!(parse_hex_color("4e60c0"), None);
        assert_eq!(parse_hex_color("#12"), None);
        assert_eq!(parse_hex_color("#12345"), None);
        assert_eq!(parse_hex_color("#1234567"), None);
        assert_eq!(parse_hex_color("#gggggg"), None);
        assert_eq!(parse_hex_color("red; } body { display: none"), None);
        assert_eq!(parse_hex_color("url(http://evil.example)"), None);
    }

    #[test]
    fn palette_from_theme_overlays_tokens_and_falls_back_to_base() {
        let mut tokens = std::collections::HashMap::new();
        tokens.insert("color-primary".to_string(), "#112233".to_string());
        tokens.insert("--color-surface".to_string(), "#222428".to_string());
        tokens.insert("color-grey-500".to_string(), "#abcdef".to_string());
        tokens.insert("color-background".to_string(), "invalid!".to_string());
        tokens.insert("unknown-token".to_string(), "#000000".to_string());

        let entry = ThemeEntry {
            id: "corp-dark".to_string(),
            file: "corp-dark.json".to_string(),
            name: "Corp Dark".to_string(),
            base: "dark".to_string(),
            builtin: false,
            tokens,
            warnings: Vec::new(),
            ok: true,
        };

        let p = palette_from_theme(&entry);
        let dark = dark_palette();
        assert!(p.is_dark);
        assert_eq!(p.primary, hex(0x112233));
        assert_eq!(p.surface, hex(0x222428));
        assert_eq!(p.grey.s500, hex(0xabcdef));
        // Invalid token falls back to base dark palette.
        assert_eq!(p.background, dark.background);
        assert_eq!(p.border, dark.border);
        assert_eq!(p.text_main, dark.text_main);
    }

    #[test]
    fn resolve_active_palette_ignores_broken_custom_theme() {
        let broken = ThemeEntry {
            id: "broken".to_string(),
            base: "dark".to_string(),
            ok: false,
            ..ThemeEntry::default()
        };
        let p = resolve_active_palette(
            ThemePreference::Light,
            WindowAppearance::Dark,
            Some(&broken),
        );
        assert_eq!(p, light_palette());
    }

    #[test]
    fn theme_preference_round_trips_theme_id() {
        assert_eq!(
            ThemePreference::from_theme_id(None),
            ThemePreference::System
        );
        assert_eq!(
            ThemePreference::from_theme_id(Some("auto")),
            ThemePreference::System
        );
        assert_eq!(
            ThemePreference::from_theme_id(Some("light")),
            ThemePreference::Light
        );
        assert_eq!(
            ThemePreference::from_theme_id(Some("dark")),
            ThemePreference::Dark
        );
        assert_eq!(
            ThemePreference::from_theme_id(Some("corp")),
            ThemePreference::System
        );
        assert_eq!(ThemePreference::System.as_theme_id(), None);
        assert_eq!(ThemePreference::Light.as_theme_id(), Some("light"));
        assert_eq!(ThemePreference::Dark.as_theme_id(), Some("dark"));
    }

    #[test]
    fn palette_fingerprint_is_deterministic_and_tracks_every_field() {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        fn hash_of<T: Hash>(v: &T) -> u64 {
            let mut h = DefaultHasher::new();
            v.hash(&mut h);
            h.finish()
        }

        let base = dark_palette();
        let base_fp = base.fingerprint();
        assert_eq!(base_fp, base.fingerprint());
        assert_eq!(hash_of(&base_fp), hash_of(&base.fingerprint()));
        assert_ne!(base_fp, light_palette().fingerprint());

        // Signed zero normalizes to the same canonical bits.
        let mut neg_zero = base;
        neg_zero.background.h = -0.0;
        let mut pos_zero = base;
        pos_zero.background.h = 0.0;
        assert_eq!(neg_zero.fingerprint(), pos_zero.fingerprint());
        assert_eq!(
            hash_of(&neg_zero.fingerprint()),
            hash_of(&pos_zero.fingerprint())
        );

        // Changing any scale shade or standalone token under the same is_dark alters the fingerprint.
        let marker = hex(0x123456);
        let variants: Vec<TpPalette> = vec![
            {
                let mut p = base;
                p.is_dark = false;
                p
            },
            {
                let mut p = base;
                p.grey.s50 = marker;
                p
            },
            {
                let mut p = base;
                p.primary_scale.s400 = marker;
                p
            },
            {
                let mut p = base;
                p.secondary_scale.s500 = marker;
                p
            },
            {
                let mut p = base;
                p.success.s600 = marker;
                p
            },
            {
                let mut p = base;
                p.warning.s300 = marker;
                p
            },
            {
                let mut p = base;
                p.danger.s700 = marker;
                p
            },
            {
                let mut p = base;
                p.info.s900 = marker;
                p
            },
            {
                let mut p = base;
                p.background = marker;
                p
            },
            {
                let mut p = base;
                p.surface = marker;
                p
            },
            {
                let mut p = base;
                p.primary = marker;
                p
            },
            {
                let mut p = base;
                p.secondary = marker;
                p
            },
            {
                let mut p = base;
                p.text_main = marker;
                p
            },
            {
                let mut p = base;
                p.text_muted = marker;
                p
            },
            {
                let mut p = base;
                p.accent = marker;
                p
            },
            {
                let mut p = base;
                p.border = marker;
                p
            },
            {
                let mut p = base;
                p.white = hex(0xfeffff);
                p
            },
        ];
        for (idx, variant) in variants.iter().enumerate() {
            assert_ne!(
                variant.fingerprint(),
                base_fp,
                "variant {idx} failed to change palette fingerprint"
            );
            assert_ne!(
                hash_of(&variant.fingerprint()),
                hash_of(&base_fp),
                "variant {idx} collided in palette fingerprint hash"
            );
        }
    }
}
