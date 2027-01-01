//! Embedded monochrome SVG icons implementing GPUI's [`AssetSource`].

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, Result, SharedString, Styled, px, svg};

/// Icon asset path for weak Wi-Fi signal (1/4).
pub const ICON_WIFI_1: &str = "icons/wifi-1.svg";
/// Icon asset path for fair Wi-Fi signal (2/4).
pub const ICON_WIFI_2: &str = "icons/wifi-2.svg";
/// Icon asset path for good Wi-Fi signal (3/4).
pub const ICON_WIFI_3: &str = "icons/wifi-3.svg";
/// Icon asset path for strong Wi-Fi signal (4/4).
pub const ICON_WIFI_4: &str = "icons/wifi-4.svg";
/// Icon asset path for protected Wi-Fi lock badge.
pub const ICON_LOCK: &str = "icons/lock.svg";
/// Icon asset path for Bluetooth header.
pub const ICON_BLUETOOTH: &str = "icons/bluetooth.svg";
/// Icon asset path for Battery header.
pub const ICON_BATTERY: &str = "icons/battery.svg";
/// Icon asset path for horizontal ellipsis (`•••`) split-button trigger.
pub const ICON_MORE_HORIZONTAL: &str = "icons/more-horizontal.svg";
/// Icon asset path for edit action.
pub const ICON_EDIT: &str = "icons/edit.svg";
/// Icon asset path for destructive forget/remove action.
pub const ICON_TRASH: &str = "icons/trash.svg";
/// Icon asset path for revealing masked input text.
pub const ICON_EYE: &str = "icons/eye.svg";
/// Icon asset path for hiding masked input text.
pub const ICON_EYE_OFF: &str = "icons/eye-off.svg";
/// Icon asset path for modal close button.
pub const ICON_CLOSE: &str = "icons/close.svg";
/// Icon asset path for audio headset Bluetooth devices.
pub const ICON_HEADPHONES: &str = "icons/headphones.svg";
/// Icon asset path for keyboard Bluetooth devices.
pub const ICON_KEYBOARD: &str = "icons/keyboard.svg";
/// Icon asset path for mouse Bluetooth devices.
pub const ICON_MOUSE: &str = "icons/mouse.svg";
/// Icon asset path for phone Bluetooth devices.
pub const ICON_PHONE: &str = "icons/phone.svg";
/// Icon asset path for generic Bluetooth devices.
pub const ICON_DEVICE: &str = "icons/device.svg";
/// Icon asset path for high output volume.
pub const ICON_VOLUME_HIGH: &str = "icons/volume-high.svg";
/// Icon asset path for low output volume.
pub const ICON_VOLUME_LOW: &str = "icons/volume-low.svg";
/// Icon asset path for muted output volume.
pub const ICON_VOLUME_MUTE: &str = "icons/volume-mute.svg";
/// Icon asset path for active microphone input.
pub const ICON_MIC: &str = "icons/mic.svg";
/// Icon asset path for muted microphone input.
pub const ICON_MIC_OFF: &str = "icons/mic-off.svg";
/// Icon asset path for dropdown chevrons.
pub const ICON_CHEVRON_DOWN: &str = "icons/chevron-down.svg";
/// Icon asset path for the Settings tab header.
pub const ICON_SETTINGS: &str = "icons/settings.svg";

const SVG_WIFI_1: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><path d="M1.5 5.5a9.5 9.5 0 0 1 13 0" opacity="0.22"/><path d="M3.7 8a6.2 6.2 0 0 1 8.6 0" opacity="0.22"/><path d="M6 10.5a3 3 0 0 1 4 0" opacity="0.22"/><rect x="7.1" y="12.2" width="1.8" height="1.8" fill="currentColor" stroke="none"/></svg>"#;

const SVG_WIFI_2: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><path d="M1.5 5.5a9.5 9.5 0 0 1 13 0" opacity="0.22"/><path d="M3.7 8a6.2 6.2 0 0 1 8.6 0" opacity="0.22"/><path d="M6 10.5a3 3 0 0 1 4 0"/><rect x="7.1" y="12.2" width="1.8" height="1.8" fill="currentColor" stroke="none"/></svg>"#;

const SVG_WIFI_3: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><path d="M1.5 5.5a9.5 9.5 0 0 1 13 0" opacity="0.22"/><path d="M3.7 8a6.2 6.2 0 0 1 8.6 0"/><path d="M6 10.5a3 3 0 0 1 4 0"/><rect x="7.1" y="12.2" width="1.8" height="1.8" fill="currentColor" stroke="none"/></svg>"#;

const SVG_WIFI_4: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><path d="M1.5 5.5a9.5 9.5 0 0 1 13 0"/><path d="M3.7 8a6.2 6.2 0 0 1 8.6 0"/><path d="M6 10.5a3 3 0 0 1 4 0"/><rect x="7.1" y="12.2" width="1.8" height="1.8" fill="currentColor" stroke="none"/></svg>"#;

const SVG_LOCK: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><rect x="3" y="7" width="10" height="7"/><path d="M5.2 7V5a2.8 2.8 0 0 1 5.6 0v2"/></svg>"#;

const SVG_BLUETOOTH: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square" stroke-linejoin="miter"><path d="M4 5l8 6-4 3V2l4 3-8 6"/></svg>"#;

const SVG_BATTERY: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><rect x="1.5" y="4.5" width="11.5" height="7"/><path d="M14.5 6.8v2.4"/><rect x="3.5" y="6.5" width="6" height="3" fill="currentColor" stroke="none"/></svg>"#;

const SVG_MORE_HORIZONTAL: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><rect x="2" y="7" width="2.2" height="2.2"/><rect x="6.9" y="7" width="2.2" height="2.2"/><rect x="11.8" y="7" width="2.2" height="2.2"/></svg>"#;

const SVG_EDIT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><path d="M10.8 2.5l2.7 2.7L5.2 13.5H2.5v-2.7z"/><path d="M9.4 3.9l2.7 2.7"/></svg>"#;

const SVG_TRASH: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><path d="M2.5 4h11"/><path d="M6 4V2.5h4V4"/><path d="M4 4l.8 9.5h6.4L12 4"/></svg>"#;

const SVG_EYE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M1.5 8s2.5-4.5 6.5-4.5S14.5 8 14.5 8s-2.5 4.5-6.5 4.5S1.5 8 1.5 8z"/><rect x="6.6" y="6.6" width="2.8" height="2.8" fill="currentColor" stroke="none"/></svg>"#;

const SVG_EYE_OFF: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><path d="M1.5 8s2.5-4.5 6.5-4.5S14.5 8 14.5 8s-2.5 4.5-6.5 4.5S1.5 8 1.5 8z"/><path d="M2.5 2.5l11 11"/></svg>"#;

const SVG_CLOSE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="square"><path d="M3.5 3.5l9 9M12.5 3.5l-9 9"/></svg>"#;

const SVG_HEADPHONES: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M2.5 9V8a5.5 5.5 0 0 1 11 0v1"/><rect x="2" y="9" width="2.8" height="4.5"/><rect x="11.2" y="9" width="2.8" height="4.5"/></svg>"#;

const SVG_KEYBOARD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><rect x="1.5" y="4" width="13" height="8"/><path d="M4 6.8h1.5M7.25 6.8h1.5M10.5 6.8H12M4.5 9.5h7"/></svg>"#;

const SVG_MOUSE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><rect x="4.5" y="2" width="7" height="12"/><path d="M8 5v2.5"/></svg>"#;

const SVG_PHONE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><rect x="4.2" y="1.8" width="7.6" height="12.4"/><path d="M7.2 12h1.6"/></svg>"#;

const SVG_DEVICE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><rect x="3" y="3" width="10" height="10"/><rect x="6.5" y="6.5" width="3" height="3" fill="currentColor" stroke="none"/></svg>"#;

const SVG_VOLUME_HIGH: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><path d="M2.5 6H5l3.5-3v10L5 10H2.5z"/><path d="M11 5.5a3.5 3.5 0 0 1 0 5"/><path d="M12.8 3.5a6.2 6.2 0 0 1 0 9"/></svg>"#;

const SVG_VOLUME_LOW: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><path d="M2.5 6H5l3.5-3v10L5 10H2.5z"/><path d="M11 5.5a3.5 3.5 0 0 1 0 5"/></svg>"#;

const SVG_VOLUME_MUTE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><path d="M2.5 6H5l3.5-3v10L5 10H2.5z"/><path d="M11 6l3.5 4M14.5 6L11 10"/></svg>"#;

const SVG_MIC: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><rect x="6" y="2" width="4" height="7"/><path d="M3.5 7.5a4.5 4.5 0 0 0 9 0"/><path d="M8 12v2M5.5 14h5"/></svg>"#;

const SVG_MIC_OFF: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><rect x="6" y="2" width="4" height="7"/><path d="M3.5 7.5a4.5 4.5 0 0 0 9 0"/><path d="M8 12v2M5.5 14h5"/><path d="M2.5 2.5l11 11"/></svg>"#;

const SVG_CHEVRON_DOWN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="square"><path d="M4 6l4 4 4-4"/></svg>"#;

const SVG_SETTINGS: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square"><circle cx="8" cy="8" r="2.5"/><path d="M8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M12.6 3.4l-1.4 1.4M4.8 11.2l-1.4 1.4"/></svg>"#;

/// Embedded static SVG asset provider passed to `gpui::Application::with_assets`.
pub struct EmbeddedAssets;

const ALL_ICONS: [(&str, &str); 25] = [
    (ICON_WIFI_1, SVG_WIFI_1),
    (ICON_WIFI_2, SVG_WIFI_2),
    (ICON_WIFI_3, SVG_WIFI_3),
    (ICON_WIFI_4, SVG_WIFI_4),
    (ICON_LOCK, SVG_LOCK),
    (ICON_BLUETOOTH, SVG_BLUETOOTH),
    (ICON_BATTERY, SVG_BATTERY),
    (ICON_MORE_HORIZONTAL, SVG_MORE_HORIZONTAL),
    (ICON_EDIT, SVG_EDIT),
    (ICON_TRASH, SVG_TRASH),
    (ICON_EYE, SVG_EYE),
    (ICON_EYE_OFF, SVG_EYE_OFF),
    (ICON_CLOSE, SVG_CLOSE),
    (ICON_HEADPHONES, SVG_HEADPHONES),
    (ICON_KEYBOARD, SVG_KEYBOARD),
    (ICON_MOUSE, SVG_MOUSE),
    (ICON_PHONE, SVG_PHONE),
    (ICON_DEVICE, SVG_DEVICE),
    (ICON_VOLUME_HIGH, SVG_VOLUME_HIGH),
    (ICON_VOLUME_LOW, SVG_VOLUME_LOW),
    (ICON_VOLUME_MUTE, SVG_VOLUME_MUTE),
    (ICON_MIC, SVG_MIC),
    (ICON_MIC_OFF, SVG_MIC_OFF),
    (ICON_CHEVRON_DOWN, SVG_CHEVRON_DOWN),
    (ICON_SETTINGS, SVG_SETTINGS),
];

impl AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let found = ALL_ICONS
            .iter()
            .find_map(|(name, data)| (*name == path).then_some(Cow::Borrowed(data.as_bytes())));
        Ok(found)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let items = ALL_ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect();
        Ok(items)
    }
}

/// Renders an embedded SVG icon at a square pixel size tinted with `color`.
#[must_use]
pub fn icon_svg(path: &'static str, size_px: f32, color: Hsla) -> gpui::Svg {
    svg().path(path).size(px(size_px)).text_color(color)
}

/// Returns the Wi-Fi signal icon path for a bucket in `1..=4`.
#[must_use]
pub const fn wifi_signal_icon(level: u8) -> &'static str {
    match level {
        1 => ICON_WIFI_1,
        2 => ICON_WIFI_2,
        3 => ICON_WIFI_3,
        _ => ICON_WIFI_4,
    }
}

/// Maps a `BlueZ` freedesktop icon hint to an embedded device icon path.
#[must_use]
pub fn bluetooth_device_icon(hint: Option<&str>) -> &'static str {
    let Some(raw) = hint else {
        return ICON_DEVICE;
    };
    let lower = raw.to_ascii_lowercase();
    if lower.contains("head") || lower.contains("audio") || lower.contains("speaker") {
        ICON_HEADPHONES
    } else if lower.contains("keyboard") {
        ICON_KEYBOARD
    } else if lower.contains("mouse") {
        ICON_MOUSE
    } else if lower.contains("phone") {
        ICON_PHONE
    } else {
        ICON_DEVICE
    }
}

/// Selects the appropriate volume or microphone icon for an audio row.
#[must_use]
pub const fn volume_icon(volume_percent: u16, muted: bool, is_input: bool) -> &'static str {
    if is_input {
        if muted || volume_percent == 0 {
            ICON_MIC_OFF
        } else {
            ICON_MIC
        }
    } else if muted || volume_percent == 0 {
        ICON_VOLUME_MUTE
    } else if volume_percent < 50 {
        ICON_VOLUME_LOW
    } else {
        ICON_VOLUME_HIGH
    }
}
