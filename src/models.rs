//! Pure domain models, sorting/filtering helpers, and command/event messages.
//!
//! Nothing in this module depends on GPUI, Tokio, or D-Bus so all logic can be
//! verified deterministically with fast unit tests and doc-tests.

use std::cmp::Ordering;

use crate::cli::ActiveTab;

// ---------------------------------------------------------------------------
// Wi-Fi
// ---------------------------------------------------------------------------

/// Software and hardware power state of the Wi-Fi radio.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct WifiRadioState {
    /// Whether the radio is software-enabled via `NetworkManager`.
    pub enabled: bool,
    /// Whether rfkill allows the radio to operate.
    pub hardware_enabled: bool,
    /// Whether a wireless adapter is present on the host.
    pub present: bool,
}

/// Security classification for a Wi-Fi access point.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WifiSecurityKind {
    /// Open network with no authentication required.
    Open,
    /// WPA/WPA2-Personal (PSK).
    Wpa2,
    /// WPA3-Personal (SAE / OWE).
    Wpa3,
    /// WPA/WPA2/WPA3-Enterprise (802.1X / EAP).
    WpaEap,
}

impl WifiSecurityKind {
    /// Returns `true` if the network requires authentication.
    #[must_use]
    pub const fn is_protected(self) -> bool {
        !matches!(self, Self::Open)
    }

    /// Returns the uppercase badge label rendered inside `SecurityBadge`.
    #[must_use]
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Open => "OPEN",
            Self::Wpa2 => "WPA2",
            Self::Wpa3 => "WPA3",
            Self::WpaEap => "WPA-EAP",
        }
    }

    /// Returns the human-readable security subtitle shown on cards and dialogs.
    #[must_use]
    pub const fn detail_label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Wpa2 => "WPA2-PSK",
            Self::Wpa3 => "WPA3-SAE",
            Self::WpaEap => "WPA-EAP",
        }
    }
}

/// Single deduplicated Wi-Fi network entry shown in the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetworkItem {
    /// Decoded UTF-8 network name (SSID).
    pub ssid: String,
    /// `NetworkManager` interface seeing this network (e.g. `"wlan0"`).
    pub interface: String,
    /// Signal strength percentage (0–100).
    pub strength: u8,
    /// Operating frequency in MHz, when reported.
    pub frequency_mhz: Option<u32>,
    /// Classified security mechanism.
    pub security: WifiSecurityKind,
    /// Whether this network is currently connected.
    pub is_active: bool,
    /// Whether a saved connection profile exists for this SSID.
    pub is_known: bool,
}

/// Point-in-time snapshot of Wi-Fi state pushed to the UI.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct WifiSnapshot {
    /// Radio power and presence state.
    pub radio: WifiRadioState,
    /// Deduplicated, sorted visible networks.
    pub networks: Vec<WifiNetworkItem>,
    /// Whether a scan request is currently in flight.
    pub scanning: bool,
    /// SSID currently being connected to, if any.
    pub connecting_ssid: Option<String>,
    /// Most recent user-visible error message, if any.
    pub error: Option<String>,
}

impl WifiSnapshot {
    /// Returns the currently active (connected) network, if one exists.
    #[must_use]
    pub fn active_network(&self) -> Option<&WifiNetworkItem> {
        self.networks.iter().find(|n| n.is_active)
    }
}

/// Returns a compact frequency band badge label (`"6G"`, `"5G"`, `"2.4G"`, or `""`).
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::band_label;
///
/// assert_eq!(band_label(Some(5180)), "5G");
/// assert_eq!(band_label(Some(2437)), "2.4G");
/// assert_eq!(band_label(Some(5955)), "6G");
/// assert_eq!(band_label(None), "");
/// ```
#[must_use]
pub const fn band_label(freq_mhz: Option<u32>) -> &'static str {
    match freq_mhz {
        Some(f) if f >= 5925 => "6G",
        Some(f) if f >= 5000 => "5G",
        Some(_) => "2.4G",
        None => "",
    }
}

/// Returns a descriptive frequency band label for subtitles (`"6 GHz"`, `"5 GHz"`, `"2.4 GHz"`, or `"Wi-Fi"`).
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::band_detail_label;
///
/// assert_eq!(band_detail_label(Some(5240)), "5 GHz");
/// assert_eq!(band_detail_label(Some(2412)), "2.4 GHz");
/// assert_eq!(band_detail_label(None), "Wi-Fi");
/// ```
#[must_use]
pub const fn band_detail_label(freq_mhz: Option<u32>) -> &'static str {
    match freq_mhz {
        Some(f) if f >= 5925 => "6 GHz",
        Some(f) if f >= 5000 => "5 GHz",
        Some(_) => "2.4 GHz",
        None => "Wi-Fi",
    }
}

/// Maps a 0–100 signal strength percentage to a 4-level icon bucket (`1..=4`).
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::signal_level;
///
/// assert_eq!(signal_level(10), 1);
/// assert_eq!(signal_level(40), 2);
/// assert_eq!(signal_level(65), 3);
/// assert_eq!(signal_level(92), 4);
/// ```
#[must_use]
pub const fn signal_level(strength: u8) -> u8 {
    match strength {
        0..=24 => 1,
        25..=49 => 2,
        50..=74 => 3,
        _ => 4,
    }
}

/// Sorts Wi-Fi networks: active first, then known by signal, then available by signal,
/// breaking ties by case-insensitive SSID.
pub fn sort_wifi_networks(networks: &mut [WifiNetworkItem]) {
    networks.sort_by(|a, b| {
        b.is_active
            .cmp(&a.is_active)
            .then_with(|| b.is_known.cmp(&a.is_known))
            .then_with(|| b.strength.cmp(&a.strength))
            .then_with(|| compare_ascii_case_insensitive(&a.ssid, &b.ssid))
    });
}

// ---------------------------------------------------------------------------
// Bluetooth
// ---------------------------------------------------------------------------

/// State of the default `BlueZ` Bluetooth adapter.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "models four independent boolean properties reported directly by BlueZ Adapter1"
)]
pub struct BluetoothAdapterState {
    /// Whether an adapter was found via `BlueZ`.
    pub present: bool,
    /// Human-readable adapter alias.
    pub alias: String,
    /// Adapter MAC address (`XX:XX:XX:XX:XX:XX`).
    pub address: String,
    /// Whether the adapter is powered on.
    pub powered: bool,
    /// Whether the adapter is discoverable to nearby devices.
    pub discoverable: bool,
    /// Whether discovery scanning is currently active.
    pub discovering: bool,
    /// Seconds remaining before automatic scan stop, when scanning.
    pub scan_remaining_secs: Option<u8>,
}

/// Single audio profile reported by `WirePlumber` (`wpctl get-profile`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothAudioProfile {
    /// `WirePlumber` profile index passed to `wpctl set-profile`.
    pub index: u32,
    /// Human-readable profile description (e.g. `"High Fidelity Playback (A2DP Sink, codec AAC)"`).
    pub description: String,
    /// Whether this profile is currently active (`*` marker).
    pub active: bool,
    /// Whether this profile can be selected (`true` for `[available]` or `[unknown]`).
    pub available: bool,
    /// `WirePlumber` profile priority (`prio=<N>`).
    pub priority: u32,
}

/// `PipeWire`/`WirePlumber` audio profile state for a connected Bluetooth device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothAudioState {
    /// `WirePlumber` audio device ID.
    pub device_id: u32,
    /// Sorted selectable audio profiles for this device.
    pub profiles: Vec<BluetoothAudioProfile>,
}

impl BluetoothAudioState {
    /// Returns the currently active audio profile, if one is marked active.
    #[must_use]
    pub fn active_profile(&self) -> Option<&BluetoothAudioProfile> {
        self.profiles.iter().find(|profile| profile.active)
    }
}

/// Single Bluetooth device entry reported by `BlueZ`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothDeviceItem {
    /// Device MAC address (`XX:XX:XX:XX:XX:XX`).
    pub address: String,
    /// Display alias (falls back to MAC address when unnamed).
    pub alias: String,
    /// Advertised remote device name, if present.
    pub name: Option<String>,
    /// Freedesktop icon category hint (e.g. `"audio-headset"`).
    pub icon: Option<String>,
    /// Whether the device is currently connected.
    pub connected: bool,
    /// Whether the device is paired.
    pub paired: bool,
    /// Whether the device is trusted.
    pub trusted: bool,
    /// Battery percentage when reported by `BlueZ`.
    pub battery_percent: Option<u8>,
    /// `PipeWire`/`WirePlumber` audio profile state when exposed for this device.
    pub audio: Option<BluetoothAudioState>,
}

impl BluetoothDeviceItem {
    /// Returns `true` when the device has no meaningful name and its alias
    /// simply mirrors its MAC address (common for unnamed BLE beacons).
    #[must_use]
    pub fn is_unnamed(&self) -> bool {
        let missing_name = self.name.as_deref().is_none_or(|n| n.trim().is_empty());
        missing_name || mac_eq(&self.alias, &self.address)
    }

    /// Returns the best user-facing label for this device.
    #[must_use]
    pub fn display_name(&self) -> &str {
        if let Some(name) = self.name.as_deref().map(str::trim)
            && !name.is_empty()
        {
            return name;
        }
        let alias = self.alias.trim();
        if alias.is_empty() {
            &self.address
        } else {
            alias
        }
    }
}

/// Kind of `BlueZ` pairing agent interaction requested from the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingPromptKind {
    /// Ask the user to confirm a 6-digit passkey matches the remote device.
    ConfirmPasskey {
        /// Numeric passkey to display (formatted zero-padded to 6 digits).
        passkey: u32,
    },
    /// Ask the user to authorize an incoming pairing/connection request.
    Authorize,
    /// Ask the user to enter a PIN code string.
    RequestPinCode,
    /// Ask the user to enter a numeric passkey.
    RequestPasskey,
    /// Display a passkey that must be typed on the remote device.
    DisplayPasskey {
        /// Numeric passkey to display.
        passkey: u32,
        /// Number of digits entered so far on the remote device.
        entered: u16,
    },
    /// Display a PIN code that must be typed on the remote device.
    DisplayPinCode {
        /// PIN code string to display.
        pincode: String,
    },
}

/// Active `BlueZ` pairing request forwarded to the UI modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingRequest {
    /// Monotonic identifier used to match replies to pending `BlueZ` callbacks.
    pub id: u64,
    /// Friendly device name (or MAC address fallback).
    pub device_name: String,
    /// Remote device MAC address.
    pub device_address: String,
    /// Prompt kind and payload.
    pub kind: PairingPromptKind,
}

/// User response to a [`PairingRequest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingDecision {
    /// Accept confirmation or authorization.
    Accept,
    /// Reject or cancel the pairing request.
    Reject,
    /// Provide a PIN code string.
    PinCode(String),
    /// Provide a numeric passkey.
    Passkey(u32),
}

/// Point-in-time snapshot of Bluetooth state pushed to the UI.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct BluetoothSnapshot {
    /// Default adapter status.
    pub adapter: BluetoothAdapterState,
    /// Known and discovered devices sorted connected → paired → available.
    pub devices: Vec<BluetoothDeviceItem>,
    /// MAC address of a device with an in-flight connect/pair/remove operation.
    pub busy_address: Option<String>,
    /// Most recent user-visible error message, if any.
    pub error: Option<String>,
}

/// Sorts Bluetooth devices: connected first, then paired, then available,
/// breaking ties by case-insensitive display name and MAC address.
pub fn sort_bluetooth_devices(devices: &mut [BluetoothDeviceItem]) {
    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.paired.cmp(&a.paired))
            .then_with(|| compare_ascii_case_insensitive(a.display_name(), b.display_name()))
            .then_with(|| a.address.cmp(&b.address))
    });
}

/// Lazily filters Bluetooth devices, hiding unnamed unpaired BLE beacons when
/// `show_unnamed` is `false`. Connected and paired devices are always retained.
pub fn filter_bluetooth_devices(
    devices: &[BluetoothDeviceItem],
    show_unnamed: bool,
) -> impl Iterator<Item = &BluetoothDeviceItem> {
    devices.iter().filter(move |device| {
        show_unnamed || device.connected || device.paired || !device.is_unnamed()
    })
}

/// Parses `wpctl list audio devices` output into `(device_id, mac_address)` pairs
/// for Bluetooth (`bluez_card.*`) audio devices.
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::parse_wpctl_bluetooth_devices;
///
/// let output = "86\talsa_card.pci-0000\taudio/device\n114\tbluez_card.24_01_6f_a1_9c_b6\taudio/device\n";
/// assert_eq!(
///     parse_wpctl_bluetooth_devices(output),
///     vec![(114, "24:01:6F:A1:9C:B6".to_owned())]
/// );
/// ```
#[must_use]
pub fn parse_wpctl_bluetooth_devices(output: &str) -> Vec<(u32, String)> {
    let mut devices = Vec::new();
    for line in output.lines() {
        let mut tokens = line.split_whitespace();
        let (Some(id_tok), Some(name_tok)) = (tokens.next(), tokens.next()) else {
            continue;
        };
        let Ok(device_id) = id_tok.parse::<u32>() else {
            continue;
        };
        let Some(rest) = name_tok.strip_prefix("bluez_card.") else {
            continue;
        };
        let raw_mac = rest.split('.').next().unwrap_or(rest);
        let octets: Vec<&str> = raw_mac.split('_').collect();
        if octets.len() != 6
            || !octets
                .iter()
                .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            continue;
        }
        let mut mac = String::with_capacity(17);
        for (idx, part) in octets.iter().enumerate() {
            if idx > 0 {
                mac.push(':');
            }
            mac.push_str(&part.to_ascii_uppercase());
        }
        devices.push((device_id, mac));
    }
    devices
}

/// Parses `wpctl get-profile <ID>` output into structured [`BluetoothAudioProfile`] entries.
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::parse_wpctl_profiles;
///
/// let output = "\
/// Profiles for device 114 (Headphones):
///    0  Off [available]  prio=0
///  * 131076  High Fidelity Playback (A2DP Sink, codec AAC) [available]  prio=133
///    2  HDMI 2 [unavailable]  prio=5700
///    13  Pro Audio [unknown]  prio=1
/// ";
/// let profiles = parse_wpctl_profiles(output);
/// assert_eq!(profiles.len(), 4);
/// assert!(profiles[1].active);
/// assert_eq!(profiles[1].index, 131076);
/// assert_eq!(profiles[1].priority, 133);
/// assert!(!profiles[2].available);
/// assert!(profiles[3].available);
/// ```
#[must_use]
pub fn parse_wpctl_profiles(output: &str) -> Vec<BluetoothAudioProfile> {
    let mut profiles = Vec::new();
    for raw_line in output.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let active = if let Some(rest) = line.strip_prefix('*') {
            line = rest.trim_start();
            true
        } else {
            false
        };

        let Some(split_pos) = line.find(char::is_whitespace) else {
            continue;
        };
        let Ok(index) = line[..split_pos].parse::<u32>() else {
            continue;
        };
        let mut body = line[split_pos..].trim();

        let mut priority = 0;
        if let Some((before_prio, prio_part)) = body.rsplit_once("prio=")
            && let Ok(parsed_prio) = prio_part.trim().parse::<u32>()
        {
            priority = parsed_prio;
            body = before_prio.trim_end();
        }

        let mut available = true;
        if let Some(open_idx) = body.rfind('[')
            && body.ends_with(']')
        {
            let tag = body[open_idx + 1..body.len() - 1].trim();
            if matches!(tag, "available" | "unavailable" | "unknown") {
                available = tag != "unavailable";
                body = body[..open_idx].trim_end();
            }
        }

        if body.is_empty() {
            continue;
        }

        profiles.push(BluetoothAudioProfile {
            index,
            description: body.to_owned(),
            active,
            available,
            priority,
        });
    }
    profiles
}

/// Sorts Bluetooth audio profiles: available first, non-Off before Off,
/// then highest priority first, breaking ties by ascending index.
pub fn sort_bluetooth_audio_profiles(profiles: &mut [BluetoothAudioProfile]) {
    profiles.sort_by(|a, b| {
        let a_is_off = a.index == 0 || a.description.eq_ignore_ascii_case("off");
        let b_is_off = b.index == 0 || b.description.eq_ignore_ascii_case("off");
        b.available
            .cmp(&a.available)
            .then_with(|| a_is_off.cmp(&b_is_off))
            .then_with(|| b.priority.cmp(&a.priority))
            .then_with(|| a.index.cmp(&b.index))
    });
}

// ---------------------------------------------------------------------------
// Battery & Power Profiles
// ---------------------------------------------------------------------------

/// High-level battery charging status displayed in the UI.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum BatteryStatus {
    /// Battery is actively charging.
    Charging,
    /// Battery is discharging on battery power.
    Discharging,
    /// Battery is fully charged.
    Full,
    /// Battery charging is paused at the configured charge limit threshold.
    Limited,
    /// Status could not be determined.
    #[default]
    Unknown,
}

impl BatteryStatus {
    /// Returns the uppercase badge text shown in the Battery header bar.
    #[must_use]
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Charging => "CHARGING",
            Self::Discharging => "DISCHARGING",
            Self::Full => "FULL",
            Self::Limited => "LIMITED",
            Self::Unknown => "UNKNOWN",
        }
    }

    /// Returns the human-readable status label displayed next to the percentage.
    #[must_use]
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Charging => "Charging",
            Self::Discharging => "Discharging",
            Self::Full => "Full",
            Self::Limited => "Limited",
            Self::Unknown => "Unknown",
        }
    }
}

/// Battery telemetry exposed to the UI (intentionally omits live wattage).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct BatteryMetrics {
    /// Whether a battery device is present.
    pub present: bool,
    /// Current state of charge (0.0–100.0).
    pub percentage: f64,
    /// Charging/discharging status.
    pub status: BatteryStatus,
    /// Estimated remaining seconds until empty or full, if known.
    pub time_remaining_secs: Option<u64>,
    /// Battery health percentage (`energy_full / energy_full_design * 100`).
    pub health_percent: Option<f64>,
    /// Current full-charge capacity in watt-hours.
    pub energy_full_wh: Option<f64>,
    /// Original design capacity in watt-hours.
    pub energy_full_design_wh: Option<f64>,
    /// Reported charge cycle count.
    pub cycle_count: Option<u32>,
    /// Configured charge-control end threshold percentage (e.g. `80`).
    pub charge_limit_percent: Option<u8>,
}

/// Active power profile backend detected at runtime.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum PowerProfileBackendKind {
    /// ASUS `asusd` controlled via the `asusctl` CLI.
    Asusctl,
    /// `power-profiles-daemon` controlled over System D-Bus.
    PowerProfilesDaemon,
    /// No supported power profile backend detected.
    #[default]
    Unavailable,
}

impl PowerProfileBackendKind {
    /// Returns the compact badge label shown on the Performance Profile card.
    #[must_use]
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Asusctl => "asusctl",
            Self::PowerProfilesDaemon => "powerprofilesdaemon",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Descriptor for a single selectable performance profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerProfileInfo {
    /// Raw backend identifier passed to `set_profile` (e.g. `"Balanced"` or `"power-saver"`).
    pub id: String,
    /// Human-readable card title.
    pub label: String,
    /// Concise subtitle describing thermal/battery behavior.
    pub description: String,
}

/// Current state of the power profile switcher.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct PowerProfileState {
    /// Which backend provides profile switching.
    pub backend: PowerProfileBackendKind,
    /// Currently active profile identifier.
    pub active_profile: Option<String>,
    /// Selectable profiles reported by the backend.
    pub available_profiles: Vec<PowerProfileInfo>,
    /// Default profile when on AC power (reported by `asusctl`).
    pub ac_profile: Option<String>,
    /// Default profile when on battery power (reported by `asusctl`).
    pub battery_profile: Option<String>,
}

/// Point-in-time snapshot of Battery & Power state pushed to the UI.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct BatterySnapshot {
    /// Current battery telemetry.
    pub metrics: BatteryMetrics,
    /// Current power profile state.
    pub profiles: PowerProfileState,
    /// Profile identifier currently being applied, if any.
    pub switching_profile: Option<String>,
    /// Most recent user-visible error message, if any.
    pub error: Option<String>,
}

/// Formats a duration in seconds as compact hours/minutes (e.g. `"2h 04m"`, `"45m"`, `"< 1m"`).
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::format_duration_hm;
///
/// assert_eq!(format_duration_hm(7440), "2h 04m");
/// assert_eq!(format_duration_hm(2700), "45m");
/// assert_eq!(format_duration_hm(45), "< 1m");
/// ```
#[must_use]
pub fn format_duration_hm(secs: u64) -> String {
    if secs < 60 {
        return "< 1m".to_owned();
    }
    let total_minutes = secs / 60;
    let hours = total_minutes / 60;
    let minutes = total_minutes % 60;
    if hours > 0 {
        format!("{hours}h {minutes:02}m")
    } else {
        format!("{minutes}m")
    }
}

/// Computes battery health percentage from full capacity and design capacity.
///
/// Returns `None` if `design <= 0.0` or `full < 0.0` or either value is non-finite.
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::compute_health_percent;
///
/// let health = compute_health_percent(52.326, 63.041);
/// assert!(health.is_some_and(|h| (h - 83.0).abs() < 0.1));
/// assert_eq!(compute_health_percent(50.0, 0.0), None);
/// ```
#[must_use]
pub fn compute_health_percent(full: f64, design: f64) -> Option<f64> {
    if !full.is_finite() || !design.is_finite() || design <= 0.0 || full < 0.0 {
        return None;
    }
    Some((full / design) * 100.0)
}

/// Computes estimated seconds until empty from energy (µWh) and discharge power (µW).
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::compute_time_to_empty_secs;
///
/// assert_eq!(compute_time_to_empty_secs(32_800_000, 16_400_000), Some(7200));
/// assert_eq!(compute_time_to_empty_secs(32_800_000, 0), None);
/// ```
#[must_use]
pub fn compute_time_to_empty_secs(energy_now_uwh: u64, power_now_uw: u64) -> Option<u64> {
    if power_now_uw == 0 {
        return None;
    }
    let secs = u128::from(energy_now_uwh) * 3600 / u128::from(power_now_uw);
    u64::try_from(secs).ok()
}

/// Computes estimated seconds until full from current/full energy (µWh) and charge power (µW).
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::compute_time_to_full_secs;
///
/// assert_eq!(compute_time_to_full_secs(40_000_000, 52_000_000, 12_000_000), Some(3600));
/// assert_eq!(compute_time_to_full_secs(52_000_000, 52_000_000, 12_000_000), None);
/// assert_eq!(compute_time_to_full_secs(40_000_000, 52_000_000, 0), None);
/// ```
#[must_use]
pub fn compute_time_to_full_secs(
    energy_now_uwh: u64,
    energy_full_uwh: u64,
    power_now_uw: u64,
) -> Option<u64> {
    if power_now_uw == 0 || energy_now_uwh >= energy_full_uwh {
        return None;
    }
    let remaining = u128::from(energy_full_uwh - energy_now_uwh);
    let secs = remaining * 3600 / u128::from(power_now_uw);
    u64::try_from(secs).ok()
}

/// Parsed fields from `asusctl profile get`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ParsedAsusctlProfile {
    /// Currently active profile name.
    pub active: Option<String>,
    /// Default profile when on AC power.
    pub ac: Option<String>,
    /// Default profile when on battery power.
    pub battery: Option<String>,
}

/// Parses the output of `asusctl profile get`.
///
/// Handles both colon-delimited (`Active profile: Balanced`) and space-delimited
/// (`AC profile Performance`) lines as emitted by `asusctl`.
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::parse_asusctl_profile_get;
///
/// let sample = "Active profile: Balanced\n\nAC profile Performance\nBattery profile Balanced\n";
/// let parsed = parse_asusctl_profile_get(sample);
/// assert_eq!(parsed.active.as_deref(), Some("Balanced"));
/// assert_eq!(parsed.ac.as_deref(), Some("Performance"));
/// assert_eq!(parsed.battery.as_deref(), Some("Balanced"));
/// ```
#[must_use]
pub fn parse_asusctl_profile_get(output: &str) -> ParsedAsusctlProfile {
    let mut parsed = ParsedAsusctlProfile::default();
    for line in output.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = strip_prefix_value(line, "Active profile") {
            parsed.active = Some(rest.to_owned());
        } else if let Some(rest) = strip_prefix_value(line, "AC profile") {
            parsed.ac = Some(rest.to_owned());
        } else if let Some(rest) = strip_prefix_value(line, "Battery profile") {
            parsed.battery = Some(rest.to_owned());
        }
    }
    parsed
}

/// Parses the output of `asusctl profile list` into ordered profile identifiers.
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::parse_asusctl_profile_list;
///
/// let profiles = parse_asusctl_profile_list("Quiet\nBalanced\nPerformance\n");
/// assert_eq!(profiles, vec!["Quiet", "Balanced", "Performance"]);
/// ```
#[must_use]
pub fn parse_asusctl_profile_list(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Builds display metadata for a power profile identifier from `asusctl` or `powerprofilesdaemon`.
#[must_use]
pub fn profile_info_from_id(id: &str) -> PowerProfileInfo {
    let (label, description) = match id.to_ascii_lowercase().as_str() {
        "quiet" | "power-saver" | "low-power" => ("Quiet", "Lower fan noise & extended battery"),
        "balanced" => ("Balanced", "Everyday thermal & power balance"),
        "performance" => ("Performance", "Maximum CPU/GPU boost & cooling"),
        _ => (id, "System performance profile"),
    };
    PowerProfileInfo {
        id: id.to_owned(),
        label: label.to_owned(),
        description: description.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Backend Command & Event Channels
// ---------------------------------------------------------------------------

/// Commands sent from the GPUI frontend to the Tokio backend runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendCommand {
    /// Trigger an immediate Wi-Fi scan.
    WifiScan,
    /// Toggle the Wi-Fi radio on or off.
    WifiSetEnabled(bool),
    /// Connect to a Wi-Fi network (using saved profile/open or provided PSK).
    WifiConnect {
        /// Target network SSID.
        ssid: String,
        /// Wireless device interface name.
        interface: String,
        /// Optional pre-shared key for new secured networks.
        password: Option<String>,
    },
    /// Disconnect the active Wi-Fi connection.
    WifiDisconnect {
        /// Optional interface name; disconnects active Wi-Fi device when `None`.
        interface: Option<String>,
    },
    /// Delete a saved Wi-Fi connection profile.
    WifiForget {
        /// SSID of the saved connection to remove.
        ssid: String,
    },
    /// Power the default Bluetooth adapter on or off.
    BtSetPowered(bool),
    /// Toggle Bluetooth adapter discoverability.
    BtSetDiscoverable(bool),
    /// Start (`true`) or stop (`false`) Bluetooth device discovery.
    BtSetScanning(bool),
    /// Connect to a paired Bluetooth device by MAC address.
    BtConnect(String),
    /// Disconnect a connected Bluetooth device by MAC address.
    BtDisconnect(String),
    /// Pair, trust, and connect a newly discovered Bluetooth device.
    BtPairAndConnect(String),
    /// Remove (unpair) a Bluetooth device by MAC address.
    BtRemove(String),
    /// Reply to a pending `BlueZ` pairing prompt.
    BtPairingReply {
        /// Identifier matching [`PairingRequest::id`].
        id: u64,
        /// User decision for the prompt.
        decision: PairingDecision,
    },
    /// Force an immediate Bluetooth and audio profile refresh.
    BtRefresh,
    /// Switch the `WirePlumber` audio profile for a connected Bluetooth device.
    BtSetAudioProfile {
        /// Device MAC address.
        address: String,
        /// `WirePlumber` profile index passed to `wpctl set-profile`.
        profile_index: u32,
    },
    /// Force an immediate battery and power profile refresh.
    BatteryRefresh,
    /// Switch the active system power profile.
    PowerProfileSet(String),
}

/// Events pushed from the Tokio backend runtime to the GPUI frontend.
///
/// Large snapshots are boxed to keep enum size small across the async channel.
#[derive(Clone, Debug, PartialEq)]
pub enum BackendEvent {
    /// Single-instance IPC activation asking the window to focus and optionally switch tabs.
    FocusAndSwitchTab(Option<ActiveTab>),
    /// Updated Wi-Fi state snapshot.
    WifiUpdated(Box<WifiSnapshot>),
    /// Updated Bluetooth state snapshot.
    BtUpdated(Box<BluetoothSnapshot>),
    /// Active `BlueZ` pairing modal (`Some`) or cleared prompt (`None`).
    BtPairingPrompt(Option<Box<PairingRequest>>),
    /// Updated Battery & Power state snapshot.
    BatteryUpdated(Box<BatterySnapshot>),
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn compare_ascii_case_insensitive(left: &str, right: &str) -> Ordering {
    left.bytes()
        .map(|b| b.to_ascii_lowercase())
        .cmp(right.bytes().map(|b| b.to_ascii_lowercase()))
        .then_with(|| left.cmp(right))
}

fn norm_mac_bytes(s: &str) -> impl Iterator<Item = u8> + '_ {
    s.trim()
        .bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| b.to_ascii_lowercase())
}

fn mac_eq(left: &str, right: &str) -> bool {
    norm_mac_bytes(left).eq(norm_mac_bytes(right))
}

fn strip_prefix_value<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(prefix)?;
    let rest = rest.strip_prefix(':').unwrap_or(rest).trim();
    if rest.is_empty() { None } else { Some(rest) }
}

#[cfg(test)]
mod tests {
    mod wifi_models {
        use crate::models::{
            WifiNetworkItem, WifiSecurityKind, band_detail_label, band_label, signal_level,
            sort_wifi_networks,
        };

        fn item(ssid: &str, strength: u8, active: bool, known: bool) -> WifiNetworkItem {
            WifiNetworkItem {
                ssid: ssid.to_owned(),
                interface: "wlan0".to_owned(),
                strength,
                frequency_mhz: Some(5180),
                security: WifiSecurityKind::Wpa2,
                is_active: active,
                is_known: known,
            }
        }

        #[test]
        fn sorts_active_then_known_then_available_by_signal() {
            let mut list = vec![
                item("Cafe", 95, false, false),
                item("Office", 55, false, true),
                item("Home", 60, true, true),
                item("Library", 80, false, true),
                item("Guest", 70, false, false),
            ];
            sort_wifi_networks(&mut list);
            let ordered: Vec<&str> = list.iter().map(|n| n.ssid.as_str()).collect();
            assert_eq!(ordered, vec!["Home", "Library", "Office", "Cafe", "Guest"]);
        }

        #[test]
        fn maps_frequency_bands() {
            assert_eq!(band_label(Some(2437)), "2.4G");
            assert_eq!(band_label(Some(5180)), "5G");
            assert_eq!(band_label(Some(6115)), "6G");
            assert_eq!(band_label(None), "");
            assert_eq!(band_detail_label(Some(2437)), "2.4 GHz");
            assert_eq!(band_detail_label(Some(5180)), "5 GHz");
            assert_eq!(band_detail_label(Some(6115)), "6 GHz");
            assert_eq!(band_detail_label(None), "Wi-Fi");
        }

        #[test]
        fn buckets_signal_strength_into_four_levels() {
            assert_eq!(signal_level(0), 1);
            assert_eq!(signal_level(24), 1);
            assert_eq!(signal_level(25), 2);
            assert_eq!(signal_level(49), 2);
            assert_eq!(signal_level(50), 3);
            assert_eq!(signal_level(74), 3);
            assert_eq!(signal_level(75), 4);
            assert_eq!(signal_level(100), 4);
        }
    }

    mod bluetooth_models {
        use crate::models::{
            BluetoothAudioProfile, BluetoothAudioState, BluetoothDeviceItem,
            filter_bluetooth_devices, parse_wpctl_bluetooth_devices, parse_wpctl_profiles,
            sort_bluetooth_audio_profiles, sort_bluetooth_devices,
        };

        fn dev(
            address: &str,
            alias: &str,
            name: Option<&str>,
            connected: bool,
            paired: bool,
        ) -> BluetoothDeviceItem {
            BluetoothDeviceItem {
                address: address.to_owned(),
                alias: alias.to_owned(),
                name: name.map(str::to_owned),
                icon: None,
                connected,
                paired,
                trusted: paired,
                battery_percent: None,
                audio: None,
            }
        }

        #[test]
        fn sorts_connected_then_paired_then_available() {
            let mut list = vec![
                dev(
                    "00:00:00:00:00:03",
                    "Speaker",
                    Some("Speaker"),
                    false,
                    false,
                ),
                dev(
                    "00:00:00:00:00:02",
                    "Keyboard",
                    Some("Keyboard"),
                    false,
                    true,
                ),
                dev(
                    "00:00:00:00:00:01",
                    "Headphones",
                    Some("Headphones"),
                    true,
                    true,
                ),
            ];
            sort_bluetooth_devices(&mut list);
            let ordered: Vec<&str> = list.iter().map(BluetoothDeviceItem::display_name).collect();
            assert_eq!(ordered, vec!["Headphones", "Keyboard", "Speaker"]);
        }

        #[test]
        fn hides_unnamed_unpaired_beacons_when_disabled() {
            let list = vec![
                dev("AA:BB:CC:DD:EE:01", "AA-BB-CC-DD-EE-01", None, false, false),
                dev(
                    "AA:BB:CC:DD:EE:02",
                    "MX Master 3",
                    Some("MX Master 3"),
                    false,
                    false,
                ),
                dev("AA:BB:CC:DD:EE:03", "AA:BB:CC:DD:EE:03", None, false, true),
            ];
            let hidden: Vec<&str> = filter_bluetooth_devices(&list, false)
                .map(|d| d.address.as_str())
                .collect();
            assert_eq!(hidden, vec!["AA:BB:CC:DD:EE:02", "AA:BB:CC:DD:EE:03"]);

            assert_eq!(filter_bluetooth_devices(&list, true).count(), 3);
        }

        #[test]
        fn parses_wpctl_bluetooth_devices_filtering_non_bluez_and_invalid_macs() {
            let output = "\
86\talsa_card.pci-0000_00_1f.3\taudio/device
114\tbluez_card.24_01_6f_a1_9c_b6\taudio/device
115\tbluez_card.24_01_6F_A1_9C_B7.1\taudio/device
116\tbluez_card.invalid_mac\taudio/device
notnum\tbluez_card.AA_BB_CC_DD_EE_FF\taudio/device
";
            assert_eq!(
                parse_wpctl_bluetooth_devices(output),
                vec![
                    (114, "24:01:6F:A1:9C:B6".to_owned()),
                    (115, "24:01:6F:A1:9C:B7".to_owned()),
                ]
            );
        }

        #[test]
        fn parses_wpctl_profiles_handling_active_unavailable_and_unknown_tags() {
            let output = "\
Profiles for device 114 (HUAWEI FreeBuds SE 5 MAX):
   0  Off [available]  prio=0
   131073  High Fidelity Playback (A2DP Sink, codec SBC) [available]  prio=132
 * 131076  High Fidelity Playback (A2DP Sink, codec AAC) [available]  prio=133
   2  Digital Stereo (HDMI 2) Output [unavailable]  prio=5700
   13  Pro Audio [unknown]  prio=1
";
            let profiles = parse_wpctl_profiles(output);
            assert_eq!(profiles.len(), 5);
            assert_eq!(profiles[0].index, 0);
            assert_eq!(profiles[0].description, "Off");
            assert!(profiles[0].available);
            assert!(!profiles[0].active);
            assert_eq!(profiles[2].index, 131_076);
            assert!(profiles[2].active);
            assert_eq!(profiles[2].priority, 133);
            assert!(!profiles[3].available);
            assert!(profiles[4].available);
        }

        #[test]
        fn sorts_audio_profiles_available_non_off_priority_desc_then_index() {
            let mut profiles = vec![
                BluetoothAudioProfile {
                    index: 0,
                    description: "Off".to_owned(),
                    active: false,
                    available: true,
                    priority: 0,
                },
                BluetoothAudioProfile {
                    index: 2,
                    description: "Unavailable HiFi".to_owned(),
                    active: false,
                    available: false,
                    priority: 999,
                },
                BluetoothAudioProfile {
                    index: 196_865,
                    description: "HSP/HFP MSBC".to_owned(),
                    active: false,
                    available: true,
                    priority: 6,
                },
                BluetoothAudioProfile {
                    index: 131_076,
                    description: "A2DP AAC".to_owned(),
                    active: true,
                    available: true,
                    priority: 133,
                },
            ];
            sort_bluetooth_audio_profiles(&mut profiles);
            let ordered: Vec<u32> = profiles.iter().map(|p| p.index).collect();
            assert_eq!(ordered, vec![131_076, 196_865, 0, 2]);

            let state = BluetoothAudioState {
                device_id: 114,
                profiles,
            };
            assert_eq!(state.active_profile().map(|p| p.index), Some(131_076));
        }
    }

    mod battery_models {
        use crate::models::{
            compute_health_percent, compute_time_to_empty_secs, compute_time_to_full_secs,
            format_duration_hm, parse_asusctl_profile_get, parse_asusctl_profile_list,
        };

        #[test]
        fn formats_durations_compactly() {
            assert_eq!(format_duration_hm(0), "< 1m");
            assert_eq!(format_duration_hm(59), "< 1m");
            assert_eq!(format_duration_hm(60), "1m");
            assert_eq!(format_duration_hm(3540), "59m");
            assert_eq!(format_duration_hm(3600), "1h 00m");
            assert_eq!(format_duration_hm(7440), "2h 04m");
        }

        #[test]
        fn returns_none_when_design_capacity_is_zero() {
            assert_eq!(compute_health_percent(50.0, 0.0), None);
        }

        #[test]
        fn returns_none_for_zero_power_eta() {
            assert_eq!(compute_time_to_empty_secs(40_000_000, 0), None);
            assert_eq!(compute_time_to_full_secs(40_000_000, 50_000_000, 0), None);
        }

        #[test]
        fn parses_asusctl_profile_get_with_and_without_colons() {
            let output =
                "Active profile: Balanced\n\nAC profile Performance\nBattery profile Balanced\n";
            let parsed = parse_asusctl_profile_get(output);
            assert_eq!(parsed.active.as_deref(), Some("Balanced"));
            assert_eq!(parsed.ac.as_deref(), Some("Performance"));
            assert_eq!(parsed.battery.as_deref(), Some("Balanced"));
        }

        #[test]
        fn parses_asusctl_profile_list_ignoring_blank_lines() {
            let output = "\nQuiet\n  Balanced  \n\nPerformance\n";
            assert_eq!(
                parse_asusctl_profile_list(output),
                vec!["Quiet", "Balanced", "Performance"]
            );
        }
    }
}
