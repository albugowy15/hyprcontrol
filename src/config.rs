//! Persistent TOML configuration for `HyprControl`.
//!
//! Configuration is stored at `$XDG_CONFIG_HOME/hyprcontrol/config.toml`
//! (falling back to `~/.config/hyprcontrol/config.toml`). Nothing in this
//! module depends on GPUI or Tokio so all parsing, validation, and I/O logic
//! can be tested deterministically.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default monospace font family matching Waybar and Hyprland.
pub const DEFAULT_FONT_FAMILY: &str = "JetBrainsMono Nerd Font";

/// Default base UI font size in pixels.
pub const DEFAULT_FONT_SIZE: f32 = 11.0;

/// Minimum allowed base UI font size in pixels.
pub const MIN_FONT_SIZE: f32 = 8.0;

/// Maximum allowed base UI font size in pixels.
pub const MAX_FONT_SIZE: f32 = 20.0;

/// Errors produced when persisting `config.toml`.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// Failed to create the configuration parent directory.
    #[error("failed to create config directory `{path}`: {source}")]
    CreateDir {
        /// Directory path that could not be created.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// Failed to serialize [`Config`] to TOML.
    #[error("failed to serialize config.toml: {0}")]
    Serialize(#[from] toml::ser::Error),
    /// Failed to write or atomically replace the config file.
    #[error("failed to write config file `{path}`: {source}")]
    Write {
        /// Destination file path.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
}

/// Built-in colorscheme presets supported by `HyprControl`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColorScheme {
    /// Original `HyprControl` emerald palette with dark and light variants.
    #[default]
    Default,
    /// Catppuccin (Mocha dark / Latte light).
    #[serde(alias = "catpuccin")]
    Catppuccin,
    /// Tokyo Night (Night dark / Day light).
    #[serde(alias = "tokyo-night", alias = "tokyo_night", alias = "tokyo night")]
    Tokyonight,
    /// Gruvbox (Dark / Light).
    Gruvbox,
    /// Rosé Pine (Main dark / Dawn light).
    #[serde(alias = "rose_pine", alias = "rosepine", alias = "rose pine")]
    RosePine,
}

impl ColorScheme {
    /// Ordered list of all built-in colorschemes shown in Settings.
    pub const ALL: [Self; 5] = [
        Self::Default,
        Self::Catppuccin,
        Self::Tokyonight,
        Self::Gruvbox,
        Self::RosePine,
    ];

    /// Returns the human-readable name for this colorscheme.
    ///
    /// # Examples
    ///
    /// ```
    /// use hyprcontrol::config::ColorScheme;
    ///
    /// assert_eq!(ColorScheme::Default.label(), "Default");
    /// assert_eq!(ColorScheme::Catppuccin.label(), "Catppuccin");
    /// assert_eq!(ColorScheme::RosePine.label(), "Rosé Pine");
    /// ```
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Catppuccin => "Catppuccin",
            Self::Tokyonight => "Tokyo Night",
            Self::Gruvbox => "Gruvbox",
            Self::RosePine => "Rosé Pine",
        }
    }

    /// Returns the flavor/variant label for this scheme in the given resolved appearance.
    ///
    /// # Examples
    ///
    /// ```
    /// use hyprcontrol::config::{ColorScheme, ResolvedAppearance};
    ///
    /// assert_eq!(ColorScheme::Catppuccin.variant_label(ResolvedAppearance::Dark), "Mocha");
    /// assert_eq!(ColorScheme::Catppuccin.variant_label(ResolvedAppearance::Light), "Latte");
    /// assert_eq!(ColorScheme::RosePine.variant_label(ResolvedAppearance::Light), "Dawn");
    /// ```
    #[must_use]
    pub const fn variant_label(self, appearance: ResolvedAppearance) -> &'static str {
        match (self, appearance) {
            (Self::Default | Self::Gruvbox, ResolvedAppearance::Dark) => "Dark",
            (Self::Default | Self::Gruvbox, ResolvedAppearance::Light) => "Light",
            (Self::Catppuccin, ResolvedAppearance::Dark) => "Mocha",
            (Self::Catppuccin, ResolvedAppearance::Light) => "Latte",
            (Self::Tokyonight, ResolvedAppearance::Dark) => "Night",
            (Self::Tokyonight, ResolvedAppearance::Light) => "Day",
            (Self::RosePine, ResolvedAppearance::Dark) => "Main",
            (Self::RosePine, ResolvedAppearance::Light) => "Dawn",
        }
    }
}

/// User-selected light/dark appearance preference.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppearanceMode {
    /// Follow the desktop environment color-scheme preference.
    #[default]
    System,
    /// Always use the dark variant of the selected colorscheme.
    Dark,
    /// Always use the light variant of the selected colorscheme.
    Light,
}

impl AppearanceMode {
    /// Ordered list of appearance modes shown in Settings.
    pub const ALL: [Self; 3] = [Self::System, Self::Dark, Self::Light];

    /// Returns the human-readable label for this mode.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    /// Returns a concise subtitle describing this mode's behavior.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::System => "Match desktop preference",
            Self::Dark => "Always use dark palette",
            Self::Light => "Always use light palette",
        }
    }

    /// Resolves this preference into a concrete [`ResolvedAppearance`].
    ///
    /// # Examples
    ///
    /// ```
    /// use hyprcontrol::config::{AppearanceMode, ResolvedAppearance};
    ///
    /// assert_eq!(AppearanceMode::System.resolve(true), ResolvedAppearance::Dark);
    /// assert_eq!(AppearanceMode::System.resolve(false), ResolvedAppearance::Light);
    /// assert_eq!(AppearanceMode::Dark.resolve(false), ResolvedAppearance::Dark);
    /// assert_eq!(AppearanceMode::Light.resolve(true), ResolvedAppearance::Light);
    /// ```
    #[must_use]
    pub const fn resolve(self, system_is_dark: bool) -> ResolvedAppearance {
        match self {
            Self::System if system_is_dark => ResolvedAppearance::Dark,
            Self::System | Self::Light => ResolvedAppearance::Light,
            Self::Dark => ResolvedAppearance::Dark,
        }
    }
}

/// Concrete dark or light appearance applied to the theme palette.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ResolvedAppearance {
    /// Dark color palette.
    Dark,
    /// Light color palette.
    Light,
}

impl ResolvedAppearance {
    /// Returns the human-readable label for this appearance.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }
}

/// Optional hex color overrides for all 19 semantic theme tokens.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorPaletteOverrides {
    /// Window background, input fill, and progress track.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    /// Sidebar, cards, list rows, modals, and dropdown menu surface.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    /// Secondary buttons, inactive profile cards, and neutral badges.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface_elevated: Option<String>,
    /// Hover state for rows, menu items, and buttons.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface_hover: Option<String>,
    /// Active nav item, active Wi-Fi/BT card, and active profile card.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface_active: Option<String>,
    /// High-contrast destructive button and error banner background.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub danger_bg: Option<String>,
    /// Protected Wi-Fi badge and warning badge background.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning_bg: Option<String>,
    /// Structural dividers and card borders.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<String>,
    /// Accent border, focused input, active profile/card border.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_active: Option<String>,
    /// Destructive button and error banner border.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_danger: Option<String>,
    /// Protected Wi-Fi badge and warning badge border.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_warning: Option<String>,
    /// Primary foreground text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fg: Option<String>,
    /// Secondary text, section headers, and inactive nav items.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fg_muted: Option<String>,
    /// Primary accent color.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// High-contrast text rendered on top of accent fills.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent_text: Option<String>,
    /// Destructive text, error banner text, critical battery.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub danger: Option<String>,
    /// Warning badge text and low battery indicator.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// Translucent modal backdrop scrim.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scrim: Option<String>,
    /// Internal divider line inside a primary accent split button.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_divider: Option<String>,
}

impl ColorPaletteOverrides {
    /// Returns `true` when no color overrides are specified.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bg.is_none()
            && self.surface.is_none()
            && self.surface_elevated.is_none()
            && self.surface_hover.is_none()
            && self.surface_active.is_none()
            && self.danger_bg.is_none()
            && self.warning_bg.is_none()
            && self.border.is_none()
            && self.border_active.is_none()
            && self.border_danger.is_none()
            && self.border_warning.is_none()
            && self.fg.is_none()
            && self.fg_muted.is_none()
            && self.accent.is_none()
            && self.accent_text.is_none()
            && self.danger.is_none()
            && self.warning.is_none()
            && self.scrim.is_none()
            && self.primary_divider.is_none()
    }

    /// Returns qualified field names for any present override values that are not valid hex colors.
    #[must_use]
    pub fn invalid_hex_fields(&self, prefix: &str) -> Vec<String> {
        let fields = [
            ("bg", self.bg.as_deref()),
            ("surface", self.surface.as_deref()),
            ("surface_elevated", self.surface_elevated.as_deref()),
            ("surface_hover", self.surface_hover.as_deref()),
            ("surface_active", self.surface_active.as_deref()),
            ("danger_bg", self.danger_bg.as_deref()),
            ("warning_bg", self.warning_bg.as_deref()),
            ("border", self.border.as_deref()),
            ("border_active", self.border_active.as_deref()),
            ("border_danger", self.border_danger.as_deref()),
            ("border_warning", self.border_warning.as_deref()),
            ("fg", self.fg.as_deref()),
            ("fg_muted", self.fg_muted.as_deref()),
            ("accent", self.accent.as_deref()),
            ("accent_text", self.accent_text.as_deref()),
            ("danger", self.danger.as_deref()),
            ("warning", self.warning.as_deref()),
            ("scrim", self.scrim.as_deref()),
            ("primary_divider", self.primary_divider.as_deref()),
        ];

        fields
            .into_iter()
            .filter_map(|(name, value)| {
                let raw = value?;
                if parse_hex_rgba(raw).is_some() {
                    None
                } else {
                    Some(format!("{prefix}.{name}"))
                }
            })
            .collect()
    }
}

/// Custom color overrides loaded from `[colors]`, `[colors.dark]`, and `[colors.light]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorOverrides {
    /// Overrides applied to both dark and light modes.
    ///
    /// Kept before `dark` and `light` so TOML serialization emits scalar keys before sub-tables.
    #[serde(flatten)]
    pub common: ColorPaletteOverrides,
    /// Overrides applied only when the resolved appearance is dark.
    #[serde(skip_serializing_if = "ColorPaletteOverrides::is_empty")]
    pub dark: ColorPaletteOverrides,
    /// Overrides applied only when the resolved appearance is light.
    #[serde(skip_serializing_if = "ColorPaletteOverrides::is_empty")]
    pub light: ColorPaletteOverrides,
}

impl ColorOverrides {
    /// Returns `true` when common, dark, and light override tables are all empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.common.is_empty() && self.dark.is_empty() && self.light.is_empty()
    }

    /// Collects all invalid hex override keys across `colors`, `colors.dark`, and `colors.light`.
    #[must_use]
    pub fn invalid_hex_fields(&self) -> Vec<String> {
        let mut invalid = self.common.invalid_hex_fields("colors");
        invalid.extend(self.dark.invalid_hex_fields("colors.dark"));
        invalid.extend(self.light.invalid_hex_fields("colors.light"));
        invalid
    }
}

/// Parses a `#RRGGBB`, `RRGGBB`, `#RRGGBBAA`, or `RRGGBBAA` hex string into packed `0xRRGGBBAA`.
///
/// # Examples
///
/// ```
/// use hyprcontrol::config::parse_hex_rgba;
///
/// assert_eq!(parse_hex_rgba("#36C692"), Some(0x36C6_92FF));
/// assert_eq!(parse_hex_rgba("1010104d"), Some(0x1010_104D));
/// assert_eq!(parse_hex_rgba("#FFF"), None);
/// ```
#[must_use]
pub fn parse_hex_rgba(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => u32::from_str_radix(hex, 16)
            .ok()
            .map(|rgb| (rgb << 8) | 0xFF),
        8 => u32::from_str_radix(hex, 16).ok(),
        _ => None,
    }
}

/// Clamps a font size into [`MIN_FONT_SIZE`]..=[`MAX_FONT_SIZE`], falling back to
/// [`DEFAULT_FONT_SIZE`] for non-finite values.
///
/// # Examples
///
/// ```
/// use hyprcontrol::config::{DEFAULT_FONT_SIZE, MAX_FONT_SIZE, MIN_FONT_SIZE, sanitize_font_size};
///
/// assert_eq!(sanitize_font_size(12.0), 12.0);
/// assert_eq!(sanitize_font_size(2.0), MIN_FONT_SIZE);
/// assert_eq!(sanitize_font_size(99.0), MAX_FONT_SIZE);
/// assert_eq!(sanitize_font_size(f32::NAN), DEFAULT_FONT_SIZE);
/// ```
#[must_use]
pub fn sanitize_font_size(size: f32) -> f32 {
    if size.is_finite() {
        size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
    } else {
        DEFAULT_FONT_SIZE
    }
}

/// User configuration persisted in `config.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Active built-in colorscheme preset.
    pub colorscheme: ColorScheme,
    /// Light/dark/system appearance mode.
    pub appearance: AppearanceMode,
    /// Font family applied to the application root.
    pub font_family: String,
    /// Base UI font size in pixels (`8.0..=20.0`).
    pub font_size: f32,
    /// Optional custom hex color overrides preserved across Settings saves.
    #[serde(skip_serializing_if = "ColorOverrides::is_empty")]
    pub colors: ColorOverrides,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            colorscheme: ColorScheme::Default,
            appearance: AppearanceMode::System,
            font_family: DEFAULT_FONT_FAMILY.to_owned(),
            font_size: DEFAULT_FONT_SIZE,
            colors: ColorOverrides::default(),
        }
    }
}

impl Config {
    /// Returns a normalized copy with clamped `font_size` and non-empty `font_family`.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.font_size = sanitize_font_size(self.font_size);
        let trimmed_font = self.font_family.trim();
        if trimmed_font.is_empty() {
            DEFAULT_FONT_FAMILY.clone_into(&mut self.font_family);
        } else if trimmed_font.len() != self.font_family.len() {
            self.font_family = trimmed_font.to_owned();
        }
        self
    }
}

/// Returns the default path to `config.toml` honoring `XDG_CONFIG_HOME` and `HOME`.
#[must_use]
pub fn config_path() -> PathBuf {
    config_path_from(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// Computes the `config.toml` path from explicit `XDG_CONFIG_HOME` and `HOME` values.
#[must_use]
pub fn config_path_from(xdg_config_home: Option<&OsStr>, home: Option<&OsStr>) -> PathBuf {
    if let Some(xdg) = xdg_config_home.filter(|s| !s.is_empty()) {
        return PathBuf::from(xdg).join("hyprcontrol").join("config.toml");
    }
    if let Some(home_dir) = home.filter(|s| !s.is_empty()) {
        return PathBuf::from(home_dir)
            .join(".config")
            .join("hyprcontrol")
            .join("config.toml");
    }
    PathBuf::from(".config")
        .join("hyprcontrol")
        .join("config.toml")
}

/// Loads `config.toml` from `path`, falling back to [`Config::default`] on missing or invalid files.
///
/// Returns an optional user-facing warning message when the file exists but could not be read,
/// parsed, or contained invalid hex overrides.
#[must_use]
pub fn load_config_from(path: &Path) -> (Config, Option<String>) {
    let contents = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => return (Config::default(), None),
        Err(err) => {
            return (
                Config::default(),
                Some(format!("Failed to read {}: {err}", path.display())),
            );
        }
    };

    let config = match toml::from_str::<Config>(&contents) {
        Ok(parsed) => parsed.sanitized(),
        Err(err) => {
            return (
                Config::default(),
                Some(format!("Invalid config.toml (using defaults): {err}")),
            );
        }
    };

    let invalid = config.colors.invalid_hex_fields();
    let warning = (!invalid.is_empty()).then(|| {
        format!(
            "Ignored invalid hex color(s) in config.toml: {}",
            invalid.join(", ")
        )
    });

    (config, warning)
}

/// Atomically writes `config` as pretty-formatted TOML to `path`.
///
/// Creates parent directories if they do not yet exist.
///
/// # Errors
///
/// Returns [`ConfigError`] if directory creation, serialization, temp file writing,
/// or atomic rename fails.
pub fn save_config_to(path: &Path, config: &Config) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| ConfigError::CreateDir {
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let sanitized = config.clone().sanitized();
    let mut encoded = toml::to_string_pretty(&sanitized)?;
    if !encoded.ends_with('\n') {
        encoded.push('\n');
    }

    let file_name = path
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("config.toml");
    let tmp_path = path.with_file_name(format!("{file_name}.tmp.{}", std::process::id()));

    if let Err(source) = fs::write(&tmp_path, encoded.as_bytes()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(ConfigError::Write {
            path: tmp_path,
            source,
        });
    }

    if let Err(source) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(ConfigError::Write {
            path: path.to_path_buf(),
            source,
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::config::{
        AppearanceMode, ColorOverrides, ColorPaletteOverrides, ColorScheme, Config,
        DEFAULT_FONT_FAMILY, DEFAULT_FONT_SIZE, MAX_FONT_SIZE, MIN_FONT_SIZE, config_path_from,
        load_config_from, parse_hex_rgba, sanitize_font_size, save_config_to,
    };

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        std::env::temp_dir().join(format!("hyprcontrol-config-test-{label}-{nanos}"))
    }

    #[test]
    fn resolves_xdg_and_home_config_paths() {
        assert_eq!(
            config_path_from(
                Some(OsStr::new("/xdg/config")),
                Some(OsStr::new("/home/alice"))
            ),
            PathBuf::from("/xdg/config/hyprcontrol/config.toml")
        );
        assert_eq!(
            config_path_from(None, Some(OsStr::new("/home/alice"))),
            PathBuf::from("/home/alice/.config/hyprcontrol/config.toml")
        );
        assert_eq!(
            config_path_from(Some(OsStr::new("")), Some(OsStr::new("/home/alice"))),
            PathBuf::from("/home/alice/.config/hyprcontrol/config.toml")
        );
        assert_eq!(
            config_path_from(None, None),
            PathBuf::from(".config/hyprcontrol/config.toml")
        );
    }

    #[test]
    fn omits_empty_colors_table_on_default_toml_roundtrip() {
        let cfg = Config::default();
        let encoded = toml::to_string_pretty(&cfg);
        assert!(encoded.is_ok());
        let Ok(text) = encoded else {
            return;
        };
        assert!(!text.contains("[colors]"));
        let decoded = toml::from_str::<Config>(&text);
        assert_eq!(decoded.ok(), Some(cfg));
    }

    #[test]
    fn roundtrips_common_dark_and_light_color_overrides() {
        let cfg = Config {
            colorscheme: ColorScheme::Catppuccin,
            appearance: AppearanceMode::Dark,
            font_family: "Fira Code".to_owned(),
            font_size: 13.0,
            colors: ColorOverrides {
                common: ColorPaletteOverrides {
                    accent: Some("#FF6600".to_owned()),
                    ..ColorPaletteOverrides::default()
                },
                dark: ColorPaletteOverrides {
                    bg: Some("#010203".to_owned()),
                    ..ColorPaletteOverrides::default()
                },
                light: ColorPaletteOverrides {
                    bg: Some("#FFFFFF".to_owned()),
                    ..ColorPaletteOverrides::default()
                },
            },
        };
        let encoded = toml::to_string_pretty(&cfg);
        assert!(encoded.is_ok());
        let Ok(text) = encoded else {
            return;
        };
        let decoded = toml::from_str::<Config>(&text);
        assert_eq!(decoded.ok(), Some(cfg));
    }

    #[test]
    fn accepts_friendly_colorscheme_aliases() {
        for (raw, expected) in [
            ("colorscheme = \"catpuccin\"", ColorScheme::Catppuccin),
            ("colorscheme = \"tokyo-night\"", ColorScheme::Tokyonight),
            ("colorscheme = \"tokyo_night\"", ColorScheme::Tokyonight),
            ("colorscheme = \"rose_pine\"", ColorScheme::RosePine),
            ("colorscheme = \"rose pine\"", ColorScheme::RosePine),
        ] {
            let parsed = toml::from_str::<Config>(raw);
            assert_eq!(parsed.ok().map(|c| c.colorscheme), Some(expected));
        }
    }

    #[test]
    fn parses_hex_rgba_values() {
        assert_eq!(parse_hex_rgba("#36C692"), Some(0x36C6_92FF));
        assert_eq!(parse_hex_rgba("36c692"), Some(0x36C6_92FF));
        assert_eq!(parse_hex_rgba("#1010104d"), Some(0x1010_104D));
        assert_eq!(parse_hex_rgba("  #abcdef80 "), Some(0xABCD_EF80));
        assert_eq!(parse_hex_rgba("#FFF"), None);
        assert_eq!(parse_hex_rgba("#GGGGGG"), None);
        assert_eq!(parse_hex_rgba(""), None);
    }

    #[test]
    fn sanitizes_font_size_and_blank_font_family() {
        assert_eq!(sanitize_font_size(1.0), MIN_FONT_SIZE);
        assert_eq!(sanitize_font_size(99.0), MAX_FONT_SIZE);
        assert_eq!(sanitize_font_size(f32::NAN), DEFAULT_FONT_SIZE);
        assert_eq!(sanitize_font_size(f32::INFINITY), DEFAULT_FONT_SIZE);

        let sanitized = Config {
            font_family: "   ".to_owned(),
            font_size: 40.0,
            ..Config::default()
        }
        .sanitized();
        assert_eq!(sanitized.font_family, DEFAULT_FONT_FAMILY);
        assert_eq!(sanitized.font_size, MAX_FONT_SIZE);
    }

    #[test]
    fn load_config_handles_missing_malformed_and_invalid_hex() {
        let dir = unique_temp_dir("load");
        let missing = dir.join("missing.toml");
        let (cfg, warn) = load_config_from(&missing);
        assert_eq!(cfg, Config::default());
        assert_eq!(warn, None);

        assert!(fs::create_dir_all(&dir).is_ok());
        let bad_toml = dir.join("bad.toml");
        assert!(fs::write(&bad_toml, "colorscheme = [not valid").is_ok());
        let (cfg, warn) = load_config_from(&bad_toml);
        assert_eq!(cfg, Config::default());
        assert!(warn.is_some());

        let bad_hex = dir.join("bad_hex.toml");
        assert!(
            fs::write(
                &bad_hex,
                "colorscheme = \"gruvbox\"\n[colors.dark]\naccent = \"nope\"\n"
            )
            .is_ok()
        );
        let (cfg, warn) = load_config_from(&bad_hex);
        assert_eq!(cfg.colorscheme, ColorScheme::Gruvbox);
        assert!(warn.is_some_and(|w| w.contains("colors.dark.accent")));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_config_creates_parent_dirs_and_persists_roundtrip() {
        let dir = unique_temp_dir("save");
        let path = dir.join("nested").join("config.toml");
        let cfg = Config {
            colorscheme: ColorScheme::RosePine,
            appearance: AppearanceMode::Light,
            font_family: "Iosevka".to_owned(),
            font_size: 14.0,
            colors: ColorOverrides::default(),
        };

        assert!(save_config_to(&path, &cfg).is_ok());
        let (loaded, warn) = load_config_from(&path);
        assert_eq!(loaded, cfg);
        assert_eq!(warn, None);

        let _ = fs::remove_dir_all(&dir);
    }
}
