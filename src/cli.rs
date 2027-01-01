//! Command-line argument parsing and tab routing types.

use clap::{Parser, ValueEnum};
use serde::{Deserialize, Serialize};

/// Top-level tabs available in `HyprControl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum ActiveTab {
    /// Wi-Fi networks and connection controls.
    Wifi,
    /// Bluetooth adapter, devices, and pairing prompts.
    Bluetooth,
    /// Battery telemetry and performance profile switching.
    Battery,
    /// Audio devices, application streams, and live level meters.
    Audio,
    /// Appearance, colorscheme, and typography configuration.
    Settings,
}

impl ActiveTab {
    /// Ordered list of primary device tabs shown at the top of the sidebar.
    pub const PRIMARY: [Self; 4] = [Self::Wifi, Self::Bluetooth, Self::Battery, Self::Audio];

    /// Ordered list of all tabs supporting keyboard shortcuts.
    pub const ALL: [Self; 5] = [
        Self::Wifi,
        Self::Bluetooth,
        Self::Battery,
        Self::Audio,
        Self::Settings,
    ];

    /// Returns the human-readable sidebar label for this tab.
    ///
    /// # Examples
    ///
    /// ```
    /// use hyprcontrol::cli::ActiveTab;
    ///
    /// assert_eq!(ActiveTab::Wifi.label(), "Wi-Fi");
    /// assert_eq!(ActiveTab::Bluetooth.label(), "Bluetooth");
    /// assert_eq!(ActiveTab::Battery.label(), "Battery");
    /// assert_eq!(ActiveTab::Audio.label(), "Audio");
    /// assert_eq!(ActiveTab::Settings.label(), "Settings");
    /// ```
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Wifi => "Wi-Fi",
            Self::Bluetooth => "Bluetooth",
            Self::Battery => "Battery",
            Self::Audio => "Audio",
            Self::Settings => "Settings",
        }
    }

    /// Returns the keyboard shortcut digit bound to this tab.
    ///
    /// # Examples
    ///
    /// ```
    /// use hyprcontrol::cli::ActiveTab;
    ///
    /// assert_eq!(ActiveTab::Wifi.shortcut_key(), '1');
    /// assert_eq!(ActiveTab::Bluetooth.shortcut_key(), '2');
    /// assert_eq!(ActiveTab::Battery.shortcut_key(), '3');
    /// assert_eq!(ActiveTab::Audio.shortcut_key(), '4');
    /// assert_eq!(ActiveTab::Settings.shortcut_key(), '5');
    /// ```
    #[must_use]
    pub const fn shortcut_key(self) -> char {
        match self {
            Self::Wifi => '1',
            Self::Bluetooth => '2',
            Self::Battery => '3',
            Self::Audio => '4',
            Self::Settings => '5',
        }
    }
}

/// Command-line options accepted by `hyprcontrol`.
#[derive(Debug, Parser)]
#[command(
    name = "hyprcontrol",
    about = "Native Wayland/Hyprland control center for Wi-Fi, Bluetooth, Battery & Power, and Audio"
)]
pub struct CliArgs {
    /// Initial tab to display (or switch to on an already-running instance).
    #[arg(long, value_enum)]
    pub tab: Option<ActiveTab>,
}

#[cfg(test)]
mod tests {
    mod parse_cli_args {
        use clap::Parser;

        use crate::cli::{ActiveTab, CliArgs};

        #[test]
        fn parses_wifi_tab_flag() {
            let parsed = CliArgs::try_parse_from(["hyprcontrol", "--tab", "wifi"]);
            assert_eq!(parsed.ok().and_then(|a| a.tab), Some(ActiveTab::Wifi));
        }

        #[test]
        fn parses_bluetooth_tab_flag() {
            let parsed = CliArgs::try_parse_from(["hyprcontrol", "--tab", "bluetooth"]);
            assert_eq!(parsed.ok().and_then(|a| a.tab), Some(ActiveTab::Bluetooth));
        }

        #[test]
        fn parses_battery_tab_flag() {
            let parsed = CliArgs::try_parse_from(["hyprcontrol", "--tab", "battery"]);
            assert_eq!(parsed.ok().and_then(|a| a.tab), Some(ActiveTab::Battery));
        }

        #[test]
        fn parses_audio_tab_flag() {
            let parsed = CliArgs::try_parse_from(["hyprcontrol", "--tab", "audio"]);
            assert_eq!(parsed.ok().and_then(|a| a.tab), Some(ActiveTab::Audio));
        }

        #[test]
        fn parses_settings_tab_flag() {
            let parsed = CliArgs::try_parse_from(["hyprcontrol", "--tab", "settings"]);
            assert_eq!(parsed.ok().and_then(|a| a.tab), Some(ActiveTab::Settings));
        }

        #[test]
        fn defaults_to_none_when_tab_omitted() {
            let parsed = CliArgs::try_parse_from(["hyprcontrol"]);
            assert_eq!(parsed.ok().and_then(|a| a.tab), None);
        }

        #[test]
        fn rejects_unknown_tab_value() {
            let parsed = CliArgs::try_parse_from(["hyprcontrol", "--tab", "unknown"]);
            assert!(parsed.is_err());
        }
    }
}
