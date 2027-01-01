//! `HyprControl` color palettes, custom override layering, and font scaling.

use std::sync::{OnceLock, RwLock};

use gpui::{Hsla, Pixels, px, rgb, rgba};

use crate::config::{
    ColorOverrides, ColorPaletteOverrides, ColorScheme, Config, DEFAULT_FONT_FAMILY,
    DEFAULT_FONT_SIZE, ResolvedAppearance, parse_hex_rgba, sanitize_font_size,
};

/// Default monospace font family matching Waybar and Hyprland.
pub const FONT_FAMILY: &str = DEFAULT_FONT_FAMILY;

/// Complete 19-token semantic color palette used across `HyprControl`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ThemePalette {
    /// Window background, input fill, and progress track.
    pub bg: Hsla,
    /// Sidebar, cards, list rows, modals, and dropdown menu surface.
    pub surface: Hsla,
    /// Secondary buttons, inactive profile cards, and neutral badges.
    pub surface_elevated: Hsla,
    /// Hover state for rows, menu items, and buttons.
    pub surface_hover: Hsla,
    /// Active nav item, active Wi-Fi/BT card, and active profile card.
    pub surface_active: Hsla,
    /// High-contrast destructive button and error banner background.
    pub danger_bg: Hsla,
    /// Protected Wi-Fi badge and warning badge background.
    pub warning_bg: Hsla,
    /// Crisp `1px` structural dividers and card borders.
    pub border: Hsla,
    /// Accent border, focused input, active profile/card border.
    pub border_active: Hsla,
    /// Destructive button and error banner border.
    pub border_danger: Hsla,
    /// Protected Wi-Fi badge and warning badge border.
    pub border_warning: Hsla,
    /// Primary foreground text.
    pub fg: Hsla,
    /// Secondary text, section headers, and inactive nav items.
    pub fg_muted: Hsla,
    /// Primary accent: buttons, toggle ON state, active bar, progress bar.
    pub accent: Hsla,
    /// High-contrast text rendered on top of accent surfaces.
    pub accent_text: Hsla,
    /// Destructive text, error banner text, critical battery (≤10%).
    pub danger: Hsla,
    /// Locked Wi-Fi badge text/icon, warning badge, low battery (≤20%).
    pub warning: Hsla,
    /// Modal backdrop scrim.
    pub scrim: Hsla,
    /// Internal divider line inside a primary accent split button.
    pub primary_divider: Hsla,
}

impl ThemePalette {
    /// Returns the built-in palette for `scheme` and `appearance`.
    #[must_use]
    pub fn for_scheme(scheme: ColorScheme, appearance: ResolvedAppearance) -> Self {
        match (scheme, appearance) {
            (ColorScheme::Default, ResolvedAppearance::Dark) => Self::default_dark(),
            (ColorScheme::Default, ResolvedAppearance::Light) => Self::default_light(),
            (ColorScheme::Catppuccin, ResolvedAppearance::Dark) => Self::catppuccin_mocha(),
            (ColorScheme::Catppuccin, ResolvedAppearance::Light) => Self::catppuccin_latte(),
            (ColorScheme::Tokyonight, ResolvedAppearance::Dark) => Self::tokyonight_night(),
            (ColorScheme::Tokyonight, ResolvedAppearance::Light) => Self::tokyonight_day(),
            (ColorScheme::Gruvbox, ResolvedAppearance::Dark) => Self::gruvbox_dark(),
            (ColorScheme::Gruvbox, ResolvedAppearance::Light) => Self::gruvbox_light(),
            (ColorScheme::RosePine, ResolvedAppearance::Dark) => Self::rose_pine_main(),
            (ColorScheme::RosePine, ResolvedAppearance::Light) => Self::rose_pine_dawn(),
        }
    }

    /// Layers common overrides, then appearance-specific overrides, on top of this palette.
    ///
    /// Invalid hex values are ignored so valid tokens continue to apply cleanly.
    #[must_use]
    pub fn with_overrides(
        mut self,
        overrides: &ColorOverrides,
        appearance: ResolvedAppearance,
    ) -> Self {
        self.apply_override_set(&overrides.common);
        match appearance {
            ResolvedAppearance::Dark => self.apply_override_set(&overrides.dark),
            ResolvedAppearance::Light => self.apply_override_set(&overrides.light),
        }
        self
    }

    /// Returns four representative preview swatches (`bg`, `surface`, `fg`, `accent`).
    #[must_use]
    pub const fn preview_swatches(self) -> [Hsla; 4] {
        [self.bg, self.surface, self.fg, self.accent]
    }

    fn apply_override_set(&mut self, set: &ColorPaletteOverrides) {
        apply_hex(&mut self.bg, set.bg.as_deref());
        apply_hex(&mut self.surface, set.surface.as_deref());
        apply_hex(&mut self.surface_elevated, set.surface_elevated.as_deref());
        apply_hex(&mut self.surface_hover, set.surface_hover.as_deref());
        apply_hex(&mut self.surface_active, set.surface_active.as_deref());
        apply_hex(&mut self.danger_bg, set.danger_bg.as_deref());
        apply_hex(&mut self.warning_bg, set.warning_bg.as_deref());
        apply_hex(&mut self.border, set.border.as_deref());
        apply_hex(&mut self.border_active, set.border_active.as_deref());
        apply_hex(&mut self.border_danger, set.border_danger.as_deref());
        apply_hex(&mut self.border_warning, set.border_warning.as_deref());
        apply_hex(&mut self.fg, set.fg.as_deref());
        apply_hex(&mut self.fg_muted, set.fg_muted.as_deref());
        apply_hex(&mut self.accent, set.accent.as_deref());
        apply_hex(&mut self.accent_text, set.accent_text.as_deref());
        apply_hex(&mut self.danger, set.danger.as_deref());
        apply_hex(&mut self.warning, set.warning.as_deref());
        apply_hex(&mut self.scrim, set.scrim.as_deref());
        apply_hex(&mut self.primary_divider, set.primary_divider.as_deref());
    }

    fn default_dark() -> Self {
        Self {
            bg: rgb(0x0010_1010).into(),
            surface: rgb(0x0016_1616).into(),
            surface_elevated: rgb(0x001E_1E1E).into(),
            surface_hover: rgb(0x0024_2424).into(),
            surface_active: rgb(0x0016_2923).into(),
            danger_bg: rgb(0x003A_1622).into(),
            warning_bg: rgb(0x002A_2417).into(),
            border: rgb(0x0028_2828).into(),
            border_active: rgb(0x0036_C692).into(),
            border_danger: rgb(0x00F3_8BA8).into(),
            border_warning: rgb(0x00F9_E2AF).into(),
            fg: rgb(0x00B8_FFF0).into(),
            fg_muted: rgb(0x006E_948C).into(),
            accent: rgb(0x0036_C692).into(),
            accent_text: rgb(0x0010_1010).into(),
            danger: rgb(0x00FF_9DB8).into(),
            warning: rgb(0x00F9_E2AF).into(),
            scrim: rgba(0x0000_00B8).into(),
            primary_divider: rgba(0x1010_104D).into(),
        }
    }

    fn default_light() -> Self {
        Self {
            bg: rgb(0x00F3_F7F5).into(),
            surface: rgb(0x00FF_FFFF).into(),
            surface_elevated: rgb(0x00E8_F0EC).into(),
            surface_hover: rgb(0x00DC_E8E2).into(),
            surface_active: rgb(0x00D7_F3E8).into(),
            danger_bg: rgb(0x00FC_E8EE).into(),
            warning_bg: rgb(0x00FD_F4DD).into(),
            border: rgb(0x00CD_DCD5).into(),
            border_active: rgb(0x0015_8F65).into(),
            border_danger: rgb(0x00C9_3A62).into(),
            border_warning: rgb(0x00B5_7B00).into(),
            fg: rgb(0x0010_241E).into(),
            fg_muted: rgb(0x004C_6E63).into(),
            accent: rgb(0x0015_8F65).into(),
            accent_text: rgb(0x00FF_FFFF).into(),
            danger: rgb(0x00A6_1C44).into(),
            warning: rgb(0x008C_5C00).into(),
            scrim: rgba(0x1024_1E73).into(),
            primary_divider: rgba(0xFFFF_FF59).into(),
        }
    }

    fn catppuccin_mocha() -> Self {
        Self {
            bg: rgb(0x0011_111B).into(),
            surface: rgb(0x001E_1E2E).into(),
            surface_elevated: rgb(0x0031_3244).into(),
            surface_hover: rgb(0x0045_475A).into(),
            surface_active: rgb(0x0027_253B).into(),
            danger_bg: rgb(0x003B_202C).into(),
            warning_bg: rgb(0x0036_3022).into(),
            border: rgb(0x0045_475A).into(),
            border_active: rgb(0x00CB_A6F7).into(),
            border_danger: rgb(0x00F3_8BA8).into(),
            border_warning: rgb(0x00F9_E2AF).into(),
            fg: rgb(0x00CD_D6F4).into(),
            fg_muted: rgb(0x00A6_ADC8).into(),
            accent: rgb(0x00CB_A6F7).into(),
            accent_text: rgb(0x0011_111B).into(),
            danger: rgb(0x00F3_8BA8).into(),
            warning: rgb(0x00F9_E2AF).into(),
            scrim: rgba(0x1111_1BB8).into(),
            primary_divider: rgba(0x1111_1B4D).into(),
        }
    }

    fn catppuccin_latte() -> Self {
        Self {
            bg: rgb(0x00E6_E9EF).into(),
            surface: rgb(0x00EF_F1F5).into(),
            surface_elevated: rgb(0x00DC_E0E8).into(),
            surface_hover: rgb(0x00CC_D0DA).into(),
            surface_active: rgb(0x00E5_DCF6).into(),
            danger_bg: rgb(0x00F6_DDE2).into(),
            warning_bg: rgb(0x00F6_EAD7).into(),
            border: rgb(0x00BC_C0CC).into(),
            border_active: rgb(0x0088_39EF).into(),
            border_danger: rgb(0x00D2_0F39).into(),
            border_warning: rgb(0x00DF_8E1D).into(),
            fg: rgb(0x004C_4F69).into(),
            fg_muted: rgb(0x006C_6F85).into(),
            accent: rgb(0x0088_39EF).into(),
            accent_text: rgb(0x00EF_F1F5).into(),
            danger: rgb(0x00D2_0F39).into(),
            warning: rgb(0x00B5_6E0C).into(),
            scrim: rgba(0x4C4F_6973).into(),
            primary_divider: rgba(0xEFF1_F559).into(),
        }
    }

    fn tokyonight_night() -> Self {
        Self {
            bg: rgb(0x0016_161E).into(),
            surface: rgb(0x001A_1B26).into(),
            surface_elevated: rgb(0x0024_283B).into(),
            surface_hover: rgb(0x0029_2E42).into(),
            surface_active: rgb(0x0020_2A42).into(),
            danger_bg: rgb(0x003B_1E2A).into(),
            warning_bg: rgb(0x0034_2B1D).into(),
            border: rgb(0x003B_4261).into(),
            border_active: rgb(0x007A_A2F7).into(),
            border_danger: rgb(0x00F7_768E).into(),
            border_warning: rgb(0x00E0_AF68).into(),
            fg: rgb(0x00C0_CAF5).into(),
            fg_muted: rgb(0x0078_7C99).into(),
            accent: rgb(0x007A_A2F7).into(),
            accent_text: rgb(0x0016_161E).into(),
            danger: rgb(0x00F7_768E).into(),
            warning: rgb(0x00E0_AF68).into(),
            scrim: rgba(0x0F10_17B8).into(),
            primary_divider: rgba(0x1616_1E4D).into(),
        }
    }

    fn tokyonight_day() -> Self {
        Self {
            bg: rgb(0x00D0_D5E3).into(),
            surface: rgb(0x00E1_E2E7).into(),
            surface_elevated: rgb(0x00D5_D6DB).into(),
            surface_hover: rgb(0x00C4_C8DA).into(),
            surface_active: rgb(0x00CD_D8F0).into(),
            danger_bg: rgb(0x00F3_DCE1).into(),
            warning_bg: rgb(0x00F0_E6D3).into(),
            border: rgb(0x00B4_B8CC).into(),
            border_active: rgb(0x002E_7DE9).into(),
            border_danger: rgb(0x00F5_2A65).into(),
            border_warning: rgb(0x008C_6C3E).into(),
            fg: rgb(0x0037_60BF).into(),
            fg_muted: rgb(0x0056_659E).into(),
            accent: rgb(0x002E_7DE9).into(),
            accent_text: rgb(0x00FF_FFFF).into(),
            danger: rgb(0x00C6_1C4D).into(),
            warning: rgb(0x008C_6C3E).into(),
            scrim: rgba(0x1A1B_2673).into(),
            primary_divider: rgba(0xFFFF_FF59).into(),
        }
    }

    fn gruvbox_dark() -> Self {
        Self {
            bg: rgb(0x001D_2021).into(),
            surface: rgb(0x0028_2828).into(),
            surface_elevated: rgb(0x003C_3836).into(),
            surface_hover: rgb(0x0050_4945).into(),
            surface_active: rgb(0x003C_3422).into(),
            danger_bg: rgb(0x0040_2120).into(),
            warning_bg: rgb(0x003D_311E).into(),
            border: rgb(0x0050_4945).into(),
            border_active: rgb(0x00FA_BD2F).into(),
            border_danger: rgb(0x00FB_4934).into(),
            border_warning: rgb(0x00FE_8019).into(),
            fg: rgb(0x00EB_DBB2).into(),
            fg_muted: rgb(0x00A8_9984).into(),
            accent: rgb(0x00FA_BD2F).into(),
            accent_text: rgb(0x001D_2021).into(),
            danger: rgb(0x00FB_4934).into(),
            warning: rgb(0x00FE_8019).into(),
            scrim: rgba(0x1D20_21B8).into(),
            primary_divider: rgba(0x1D20_214D).into(),
        }
    }

    fn gruvbox_light() -> Self {
        Self {
            bg: rgb(0x00F2_E5BC).into(),
            surface: rgb(0x00FB_F1C7).into(),
            surface_elevated: rgb(0x00EB_DBB2).into(),
            surface_hover: rgb(0x00D5_C4A1).into(),
            surface_active: rgb(0x00EF_E0AE).into(),
            danger_bg: rgb(0x00F5_D5D0).into(),
            warning_bg: rgb(0x00F5_E1C0).into(),
            border: rgb(0x00BD_AE93).into(),
            border_active: rgb(0x00B5_7614).into(),
            border_danger: rgb(0x009D_0006).into(),
            border_warning: rgb(0x00AF_3A03).into(),
            fg: rgb(0x003C_3836).into(),
            fg_muted: rgb(0x0066_5C54).into(),
            accent: rgb(0x00B5_7614).into(),
            accent_text: rgb(0x00FB_F1C7).into(),
            danger: rgb(0x009D_0006).into(),
            warning: rgb(0x00AF_3A03).into(),
            scrim: rgba(0x3C38_3673).into(),
            primary_divider: rgba(0xFBF1_C759).into(),
        }
    }

    fn rose_pine_main() -> Self {
        Self {
            bg: rgb(0x0019_1724).into(),
            surface: rgb(0x001F_1D2E).into(),
            surface_elevated: rgb(0x0026_233A).into(),
            surface_hover: rgb(0x0039_3552).into(),
            surface_active: rgb(0x002E_2538).into(),
            danger_bg: rgb(0x003D_1F2C).into(),
            warning_bg: rgb(0x003A_3024).into(),
            border: rgb(0x0040_3D52).into(),
            border_active: rgb(0x00EB_BCBA).into(),
            border_danger: rgb(0x00EB_6F92).into(),
            border_warning: rgb(0x00F6_C177).into(),
            fg: rgb(0x00E0_DEF4).into(),
            fg_muted: rgb(0x0090_8CAA).into(),
            accent: rgb(0x00EB_BCBA).into(),
            accent_text: rgb(0x0019_1724).into(),
            danger: rgb(0x00EB_6F92).into(),
            warning: rgb(0x00F6_C177).into(),
            scrim: rgba(0x1917_24B8).into(),
            primary_divider: rgba(0x1917_244D).into(),
        }
    }

    fn rose_pine_dawn() -> Self {
        Self {
            bg: rgb(0x00FA_F4ED).into(),
            surface: rgb(0x00FF_FAF3).into(),
            surface_elevated: rgb(0x00F2_E9E1).into(),
            surface_hover: rgb(0x00DF_DAD9).into(),
            surface_active: rgb(0x00F5_E3E2).into(),
            danger_bg: rgb(0x00F6_DEE4).into(),
            warning_bg: rgb(0x00F7_EBDA).into(),
            border: rgb(0x00CE_CACD).into(),
            border_active: rgb(0x00D7_827E).into(),
            border_danger: rgb(0x00B4_637A).into(),
            border_warning: rgb(0x00EA_9D34).into(),
            fg: rgb(0x0057_5279).into(),
            fg_muted: rgb(0x0079_7593).into(),
            accent: rgb(0x00D7_827E).into(),
            accent_text: rgb(0x00FF_FAF3).into(),
            danger: rgb(0x00B4_637A).into(),
            warning: rgb(0x00B5_741A).into(),
            scrim: rgba(0x5752_7973).into(),
            primary_divider: rgba(0xFFFA_F359).into(),
        }
    }
}

fn apply_hex(slot: &mut Hsla, raw: Option<&str>) {
    if let Some(hex) = raw.and_then(parse_hex_rgba) {
        *slot = rgba(hex).into();
    }
}

struct ActiveThemeState {
    palette: ThemePalette,
    font_scale: f32,
}

fn state_lock() -> &'static RwLock<ActiveThemeState> {
    static ACTIVE_THEME: OnceLock<RwLock<ActiveThemeState>> = OnceLock::new();
    ACTIVE_THEME.get_or_init(|| {
        RwLock::new(ActiveThemeState {
            palette: ThemePalette::default_dark(),
            font_scale: 1.0,
        })
    })
}

fn active_palette() -> ThemePalette {
    state_lock()
        .read()
        .map_or_else(|_| ThemePalette::default_dark(), |guard| guard.palette)
}

fn active_font_scale() -> f32 {
    state_lock().read().map_or(1.0, |guard| guard.font_scale)
}

/// Applies `config`'s colorscheme, custom overrides, and font scale for `appearance`.
pub fn apply(config: &Config, appearance: ResolvedAppearance) {
    let palette = ThemePalette::for_scheme(config.colorscheme, appearance)
        .with_overrides(&config.colors, appearance);
    let font_scale = sanitize_font_size(config.font_size) / DEFAULT_FONT_SIZE;
    if let Ok(mut guard) = state_lock().write() {
        guard.palette = palette;
        guard.font_scale = font_scale;
    }
}

/// Scales a base font size in pixels by `scale`, clamped to a readable range.
#[must_use]
pub fn scale_font_px(base_px: f32, scale: f32) -> f32 {
    (base_px * scale).clamp(6.0, 64.0)
}

/// Returns a scaled GPUI [`Pixels`] value for a base text size using the active font scale.
#[must_use]
pub fn text_px(base_px: f32) -> Pixels {
    px(scale_font_px(base_px, active_font_scale()))
}

/// Window background, input fill, and progress track.
#[must_use]
pub fn bg() -> Hsla {
    active_palette().bg
}

/// Sidebar, cards, list rows, modals, and dropdown menu surface.
#[must_use]
pub fn surface() -> Hsla {
    active_palette().surface
}

/// Secondary buttons, inactive profile cards, and neutral badges.
#[must_use]
pub fn surface_elevated() -> Hsla {
    active_palette().surface_elevated
}

/// Hover state for rows, menu items, and buttons.
#[must_use]
pub fn surface_hover() -> Hsla {
    active_palette().surface_hover
}

/// Active nav item, active Wi-Fi/BT card, and active profile card.
#[must_use]
pub fn surface_active() -> Hsla {
    active_palette().surface_active
}

/// High-contrast destructive button and error banner background.
#[must_use]
pub fn danger_bg() -> Hsla {
    active_palette().danger_bg
}

/// Protected Wi-Fi badge and warning badge background.
#[must_use]
pub fn warning_bg() -> Hsla {
    active_palette().warning_bg
}

/// Crisp `1px` structural dividers and card borders.
#[must_use]
pub fn border() -> Hsla {
    active_palette().border
}

/// Accent border, focused input, active profile/card border.
#[must_use]
pub fn border_active() -> Hsla {
    active_palette().border_active
}

/// Destructive button and error banner border.
#[must_use]
pub fn border_danger() -> Hsla {
    active_palette().border_danger
}

/// Protected Wi-Fi badge and warning badge border.
#[must_use]
pub fn border_warning() -> Hsla {
    active_palette().border_warning
}

/// Primary foreground text.
#[must_use]
pub fn fg() -> Hsla {
    active_palette().fg
}

/// Secondary text, section headers, and inactive nav items.
#[must_use]
pub fn fg_muted() -> Hsla {
    active_palette().fg_muted
}

/// Primary accent: buttons, toggle ON state, active bar, progress bar.
#[must_use]
pub fn accent() -> Hsla {
    active_palette().accent
}

/// High-contrast text on accent surfaces.
#[must_use]
pub fn accent_text() -> Hsla {
    active_palette().accent_text
}

/// Destructive text, error banner text, critical battery (≤10%).
#[must_use]
pub fn danger() -> Hsla {
    active_palette().danger
}

/// Locked Wi-Fi badge text/icon, warning badge, low battery (≤20%).
#[must_use]
pub fn warning() -> Hsla {
    active_palette().warning
}

/// Modal backdrop scrim.
#[must_use]
pub fn scrim() -> Hsla {
    active_palette().scrim
}

/// Internal divider line inside a primary accent split button.
#[must_use]
pub fn primary_divider() -> Hsla {
    active_palette().primary_divider
}

#[cfg(test)]
mod tests {
    use gpui::{Hsla, rgb, rgba};

    use crate::config::{ColorOverrides, ColorPaletteOverrides, ColorScheme, ResolvedAppearance};
    use crate::ui::theme::{ThemePalette, scale_font_px};

    #[test]
    fn default_dark_matches_original_tokens() {
        let p = ThemePalette::for_scheme(ColorScheme::Default, ResolvedAppearance::Dark);
        assert_eq!(p.bg, Hsla::from(rgb(0x0010_1010)));
        assert_eq!(p.accent, Hsla::from(rgb(0x0036_C692)));
        assert_eq!(p.fg, Hsla::from(rgb(0x00B8_FFF0)));
    }

    #[test]
    fn all_schemes_have_distinct_dark_and_light_backgrounds() {
        for scheme in ColorScheme::ALL {
            let dark = ThemePalette::for_scheme(scheme, ResolvedAppearance::Dark);
            let light = ThemePalette::for_scheme(scheme, ResolvedAppearance::Light);
            assert_ne!(dark.bg, light.bg, "{scheme:?} dark/light bg should differ");
        }
    }

    #[test]
    fn overrides_follow_mode_over_common_over_preset_and_ignore_invalid_hex() {
        let overrides = ColorOverrides {
            common: ColorPaletteOverrides {
                accent: Some("#112233".to_owned()),
                fg: Some("#445566".to_owned()),
                border: Some("not-a-hex".to_owned()),
                ..ColorPaletteOverrides::default()
            },
            dark: ColorPaletteOverrides {
                accent: Some("#AABBCCDD".to_owned()),
                ..ColorPaletteOverrides::default()
            },
            light: ColorPaletteOverrides::default(),
        };

        let base_dark = ThemePalette::for_scheme(ColorScheme::Default, ResolvedAppearance::Dark);
        let dark = base_dark.with_overrides(&overrides, ResolvedAppearance::Dark);
        assert_eq!(dark.accent, Hsla::from(rgba(0xAABB_CCDD)));
        assert_eq!(dark.fg, Hsla::from(rgba(0x4455_66FF)));
        assert_eq!(dark.border, base_dark.border);

        let light = ThemePalette::for_scheme(ColorScheme::Default, ResolvedAppearance::Light)
            .with_overrides(&overrides, ResolvedAppearance::Light);
        assert_eq!(light.accent, Hsla::from(rgba(0x1122_33FF)));
    }

    #[test]
    fn scales_font_sizes_proportionally() {
        assert!((scale_font_px(11.0, 1.0) - 11.0).abs() < f32::EPSILON);
        assert!((scale_font_px(11.0, 1.5) - 16.5).abs() < f32::EPSILON);
        assert!((scale_font_px(2.0, 1.0) - 6.0).abs() < f32::EPSILON);
        assert!((scale_font_px(50.0, 2.0) - 64.0).abs() < f32::EPSILON);
    }
}
