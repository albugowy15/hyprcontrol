//! `HyprControl` color and typography design tokens matching the Figma dark theme.

use gpui::{Hsla, rgb, rgba};

/// Global monospace font family matching Waybar and Hyprland.
pub const FONT_FAMILY: &str = "JetBrainsMono Nerd Font";

/// Window background, input fill, and progress track (`#101010`).
#[must_use]
pub fn bg() -> Hsla {
    rgb(0x0010_1010).into()
}

/// Sidebar, cards, list rows, modals, and dropdown menu surface (`#161616`).
#[must_use]
pub fn surface() -> Hsla {
    rgb(0x0016_1616).into()
}

/// Secondary buttons, inactive profile cards, and neutral badges (`#1E1E1E`).
#[must_use]
pub fn surface_elevated() -> Hsla {
    rgb(0x001E_1E1E).into()
}

/// Hover state for rows, menu items, and buttons (`#242424`).
#[must_use]
pub fn surface_hover() -> Hsla {
    rgb(0x0024_2424).into()
}

/// Active nav item, active Wi-Fi/BT card, and active profile card (`#162923`).
#[must_use]
pub fn surface_active() -> Hsla {
    rgb(0x0016_2923).into()
}

/// High-contrast destructive button and error banner background (`#3A1622`).
#[must_use]
pub fn danger_bg() -> Hsla {
    rgb(0x003A_1622).into()
}

/// Protected Wi-Fi badge and warning badge background (`#2A2417`).
#[must_use]
pub fn warning_bg() -> Hsla {
    rgb(0x002A_2417).into()
}

/// Crisp `1px` structural dividers and card borders (`#282828`).
#[must_use]
pub fn border() -> Hsla {
    rgb(0x0028_2828).into()
}

/// Accent border, focused input, active profile/card border (`#36C692`).
#[must_use]
pub fn border_active() -> Hsla {
    rgb(0x0036_C692).into()
}

/// Destructive button and error banner border (`#F38BA8`).
#[must_use]
pub fn border_danger() -> Hsla {
    rgb(0x00F3_8BA8).into()
}

/// Protected Wi-Fi badge and warning badge border (`#F9E2AF`).
#[must_use]
pub fn border_warning() -> Hsla {
    rgb(0x00F9_E2AF).into()
}

/// Primary foreground text (`#B8FFF0`).
#[must_use]
pub fn fg() -> Hsla {
    rgb(0x00B8_FFF0).into()
}

/// Secondary text, section headers, and inactive nav items (`#6E948C`).
#[must_use]
pub fn fg_muted() -> Hsla {
    rgb(0x006E_948C).into()
}

/// Primary accent: buttons, toggle ON state, active bar, progress bar (`#36C692`).
#[must_use]
pub fn accent() -> Hsla {
    rgb(0x0036_C692).into()
}

/// High-contrast text on `#36C692` accent surfaces (`#101010`).
#[must_use]
pub fn accent_text() -> Hsla {
    rgb(0x0010_1010).into()
}

/// Destructive text, error banner text, critical battery (≤10%) (`#FF9DB8`).
#[must_use]
pub fn danger() -> Hsla {
    rgb(0x00FF_9DB8).into()
}

/// Locked Wi-Fi badge text/icon, warning badge, low battery (≤20%) (`#F9E2AF`).
#[must_use]
pub fn warning() -> Hsla {
    rgb(0x00F9_E2AF).into()
}

/// Modal backdrop scrim (`rgba(0, 0, 0, 0.72)`).
#[must_use]
pub fn scrim() -> Hsla {
    rgba(0x0000_00B8).into()
}

/// Internal divider line inside a primary accent split button (`rgba(16, 16, 16, 0.30)`).
#[must_use]
pub fn primary_divider() -> Hsla {
    rgba(0x1010_104D).into()
}
