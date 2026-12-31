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

/// Single audio profile reported by `PipeWire`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothAudioProfile {
    /// `PipeWire` profile index passed to `set_param(ParamType::Profile, ...)`.
    pub index: u32,
    /// Human-readable profile description (e.g. `"High Fidelity Playback (A2DP Sink, codec AAC)"`).
    pub description: String,
    /// Whether this profile is currently active (`*` marker).
    pub active: bool,
    /// Whether this profile can be selected (`true` for available or unknown availability).
    pub available: bool,
    /// `PipeWire` profile priority.
    pub priority: u32,
}

/// `PipeWire` audio profile state for a connected Bluetooth device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothAudioState {
    /// `PipeWire` audio device ID.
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

/// Parses an uppercase Bluetooth MAC address from a `PipeWire` `bluez_card.*` device name.
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::parse_bluez_card_mac;
///
/// assert_eq!(
///     parse_bluez_card_mac("bluez_card.24_01_6f_a1_9c_b6"),
///     Some("24:01:6F:A1:9C:B6".to_owned())
/// );
/// assert_eq!(
///     parse_bluez_card_mac("bluez_card.24_01_6F_A1_9C_B7.1"),
///     Some("24:01:6F:A1:9C:B7".to_owned())
/// );
/// assert_eq!(parse_bluez_card_mac("alsa_card.pci-0000_00_1f.3"), None);
/// ```
#[must_use]
pub fn parse_bluez_card_mac(device_name: &str) -> Option<String> {
    let rest = device_name.strip_prefix("bluez_card.")?;
    let raw_mac = rest.split('.').next().unwrap_or(rest);
    let octets: Vec<&str> = raw_mac.split('_').collect();
    if octets.len() != 6
        || !octets
            .iter()
            .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return None;
    }
    let mut mac = String::with_capacity(17);
    for (idx, part) in octets.iter().enumerate() {
        if idx > 0 {
            mac.push(':');
        }
        mac.push_str(&part.to_ascii_uppercase());
    }
    Some(mac)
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
// Audio (Native PipeWire)
// ---------------------------------------------------------------------------

/// Maximum volume percentage allowed by the Audio sliders (`150%`).
pub const AUDIO_MAX_VOLUME_PERCENT: u16 = 150;

/// Per-tick linear decay step applied to peak visualizer bars (~33 ms ticks).
pub const PEAK_DECAY_STEP: f32 = 0.045;

/// Converts a `PipeWire` cubic-scaled linear gain (`1.0 == 100%`) to `0..=150%`.
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::pipewire_linear_to_percent;
///
/// assert_eq!(pipewire_linear_to_percent(0.0), 0);
/// assert_eq!(pipewire_linear_to_percent(0.512), 80);
/// assert_eq!(pipewire_linear_to_percent(1.0), 100);
/// assert_eq!(pipewire_linear_to_percent(3.375), 150);
/// ```
#[must_use]
pub fn pipewire_linear_to_percent(linear: f32) -> u16 {
    if !linear.is_finite() || linear <= 0.0 {
        return 0;
    }
    let scaled = (linear.cbrt() * 100.0)
        .round()
        .clamp(0.0, f32::from(AUDIO_MAX_VOLUME_PERCENT));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "value is explicitly clamped to 0.0..=150.0 before casting to u16"
    )]
    {
        scaled as u16
    }
}

/// Converts a `0..=150%` UI volume percentage to a `PipeWire` linear gain (`percent/100` cubed).
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::percent_to_pipewire_linear;
///
/// assert!((percent_to_pipewire_linear(0) - 0.0).abs() < 1e-6);
/// assert!((percent_to_pipewire_linear(100) - 1.0).abs() < 1e-6);
/// assert!((percent_to_pipewire_linear(150) - 3.375).abs() < 1e-4);
/// ```
#[must_use]
pub fn percent_to_pipewire_linear(percent: u16) -> f32 {
    let x = f32::from(percent.min(AUDIO_MAX_VOLUME_PERCENT)) / 100.0;
    x * x * x
}

/// Smooths a peak meter level with instant attack and linear decay by [`PEAK_DECAY_STEP`].
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::{PEAK_DECAY_STEP, decay_peak_level};
///
/// assert!((decay_peak_level(0.2, 0.8) - 0.8).abs() < 1e-6);
/// assert!((decay_peak_level(0.5, 0.0) - (0.5 - PEAK_DECAY_STEP)).abs() < 1e-6);
/// assert_eq!(decay_peak_level(0.02, 0.0), 0.0);
/// ```
#[must_use]
pub fn decay_peak_level(previous: f32, incoming: f32) -> f32 {
    let prev = if previous.is_finite() {
        previous.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let next = if incoming.is_finite() {
        incoming.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if next >= prev {
        next
    } else {
        (prev - PEAK_DECAY_STEP).max(next).max(0.0)
    }
}

/// Extracts a node name from a `PipeWire` `default` metadata value (`{"name":"..."}`).
///
/// Falls back to a trimmed non-empty raw string when the value is not JSON.
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::parse_default_metadata_node_name;
///
/// assert_eq!(
///     parse_default_metadata_node_name(r#"{"name":"alsa_output.speaker"}"#),
///     Some("alsa_output.speaker".to_owned())
/// );
/// assert_eq!(
///     parse_default_metadata_node_name("alsa_input.mic"),
///     Some("alsa_input.mic".to_owned())
/// );
/// assert_eq!(parse_default_metadata_node_name(""), None);
/// ```
#[must_use]
pub fn parse_default_metadata_node_name(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(trimmed) {
        return parsed
            .get("name")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
    }
    Some(trimmed.to_owned())
}

/// Sub-tabs inside the Audio view mirroring `pavucontrol`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
pub enum AudioSubTab {
    /// Active application playback streams (`Stream/Output/Audio`).
    #[default]
    Playback,
    /// Active application recording streams (`Stream/Input/Audio`).
    Recording,
    /// Output devices (`Audio/Sink`).
    Output,
    /// Input devices (`Audio/Source`).
    Input,
    /// Audio card profile switcher (`PipeWire:Interface:Device`).
    Profiles,
}

impl AudioSubTab {
    /// Ordered list of all sub-tabs displayed inside the Audio view.
    pub const ALL: [Self; 5] = [
        Self::Playback,
        Self::Recording,
        Self::Output,
        Self::Input,
        Self::Profiles,
    ];

    /// Returns the human-readable label for this sub-tab.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Playback => "Playback",
            Self::Recording => "Recording",
            Self::Output => "Output",
            Self::Input => "Input",
            Self::Profiles => "Profiles",
        }
    }

    /// Returns the [`AudioMeterScope`] matching this visible sub-tab.
    #[must_use]
    pub const fn meter_scope(self) -> AudioMeterScope {
        match self {
            Self::Playback => AudioMeterScope::Playback,
            Self::Recording => AudioMeterScope::Recording,
            Self::Output => AudioMeterScope::Output,
            Self::Input => AudioMeterScope::Input,
            Self::Profiles => AudioMeterScope::None,
        }
    }
}

/// Controls which `PipeWire` nodes currently have passive peak meter streams attached.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
pub enum AudioMeterScope {
    /// No meters active (used when another top-level tab is visible).
    #[default]
    None,
    /// Meter unpaused playback streams (`Stream/Output/Audio`).
    Playback,
    /// Meter sources feeding unpaused recording streams (`Stream/Input/Audio`).
    Recording,
    /// Meter output devices (`Audio/Sink`).
    Output,
    /// Meter input devices (`Audio/Source`).
    Input,
}

/// Identifies a single audio target for live peak metering.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum AudioMeterKey {
    /// Output device (`Audio/Sink`) node ID.
    Sink(u32),
    /// Input device (`Audio/Source`) node ID.
    Source(u32),
    /// Playback stream (`Stream/Output/Audio`) node ID.
    PlaybackStream(u32),
    /// Recording stream (`Stream/Input/Audio`) node ID.
    RecordingStream(u32),
}

/// Single output (`Audio/Sink`) or input (`Audio/Source`) device entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDeviceItem {
    /// `PipeWire` node object ID.
    pub id: u32,
    /// `PipeWire` persistent `object.serial` used for `target.object` routing.
    pub serial: u64,
    /// Internal `node.name` used as the default-device metadata value.
    pub name: String,
    /// Human-readable device description.
    pub description: String,
    /// Active hardware route description, when reported.
    pub active_route: Option<String>,
    /// Current volume percentage (`0..=150`).
    pub volume_percent: u16,
    /// Number of audio channels reported by `PipeWire`.
    pub channel_count: u8,
    /// Whether the device is muted.
    pub muted: bool,
    /// Whether this device is currently the system default.
    pub is_default: bool,
    /// Parent `PipeWire:Interface:Device` card ID, when associated with a hardware/Bluetooth card.
    pub card_id: Option<u32>,
}

/// Physical or Bluetooth audio card (`PipeWire:Interface:Device`) with selectable profiles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioCardItem {
    /// `PipeWire` device global ID.
    pub id: u32,
    /// Internal `device.name` (e.g. `alsa_card.*` or `bluez_card.*`).
    pub name: String,
    /// Human-readable card description.
    pub description: String,
    /// Sorted selectable audio profiles for this card.
    pub profiles: Vec<BluetoothAudioProfile>,
}

impl AudioCardItem {
    /// Returns the currently active profile for this card, if one is marked active.
    #[must_use]
    pub fn active_profile(&self) -> Option<&BluetoothAudioProfile> {
        self.profiles.iter().find(|profile| profile.active)
    }
}

/// Single active application playback or recording stream entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioStreamItem {
    /// `PipeWire` node object ID.
    pub id: u32,
    /// `PipeWire` persistent `object.serial` used for passive peak metering.
    pub serial: u64,
    /// Human-readable application name.
    pub app_name: String,
    /// Optional stream media title (e.g. `"Playback"` or track title).
    pub media_name: Option<String>,
    /// Node ID of the currently linked/targeted sink or source, if known.
    pub device_id: Option<u32>,
    /// Current volume percentage (`0..=150`).
    pub volume_percent: u16,
    /// Number of audio channels reported by `PipeWire`.
    pub channel_count: u8,
    /// Whether the stream is muted.
    pub muted: bool,
    /// Whether the stream is currently idle/suspended (`!= running`).
    pub paused: bool,
}

/// Point-in-time snapshot of the native `PipeWire` audio graph pushed to the UI.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct AudioSnapshot {
    /// Whether a live `PipeWire` connection is established.
    pub available: bool,
    /// Active playback application streams (`Stream/Output/Audio`).
    pub playback_streams: Vec<AudioStreamItem>,
    /// Active recording application streams (`Stream/Input/Audio`).
    pub recording_streams: Vec<AudioStreamItem>,
    /// Available output devices (`Audio/Sink`).
    pub output_devices: Vec<AudioDeviceItem>,
    /// Available input devices (`Audio/Source`).
    pub input_devices: Vec<AudioDeviceItem>,
    /// Configurable audio cards (`PipeWire:Interface:Device`) and their profiles.
    pub cards: Vec<AudioCardItem>,
    /// Most recent user-visible error message, if any.
    pub error: Option<String>,
}

/// Live smoothed peak levels (`0.0..=1.0`) keyed by [`AudioMeterKey`].
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AudioLevels {
    /// Current normalized peak intensity per metered device/stream.
    pub peaks: std::collections::HashMap<AudioMeterKey, f32>,
}

/// Sorts audio devices stably by case-insensitive description then node ID so rows
/// never jump beneath the cursor when switching the active default device.
pub fn sort_audio_devices(devices: &mut [AudioDeviceItem]) {
    devices.sort_by(|a, b| {
        compare_ascii_case_insensitive(&a.description, &b.description).then_with(|| a.id.cmp(&b.id))
    });
}

/// Sorts audio cards stably by case-insensitive description then device ID.
pub fn sort_audio_cards(cards: &mut [AudioCardItem]) {
    cards.sort_by(|a, b| {
        compare_ascii_case_insensitive(&a.description, &b.description).then_with(|| a.id.cmp(&b.id))
    });
}

/// Sorts audio streams: running streams first, then case-insensitive app name, then node ID.
pub fn sort_audio_streams(streams: &mut [AudioStreamItem]) {
    streams.sort_by(|a, b| {
        a.paused
            .cmp(&b.paused)
            .then_with(|| compare_ascii_case_insensitive(&a.app_name, &b.app_name))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// Returns `true` for internal mixer/meter streams or passive filter-chain nodes that
/// should be hidden from the user-facing Playback/Recording lists.
///
/// # Examples
///
/// ```
/// use hyprcontrol::models::is_internal_audio_stream;
///
/// assert!(is_internal_audio_stream(Some("org.hyprcontrol"), Some("hyprcontrol-meter"), true, false));
/// assert!(is_internal_audio_stream(None, Some("capture.rnnoise_source"), true, false));
/// assert!(!is_internal_audio_stream(None, Some("Google Chrome"), false, true));
/// ```
#[must_use]
pub fn is_internal_audio_stream(
    app_id: Option<&str>,
    node_name: Option<&str>,
    is_passive: bool,
    has_app_name: bool,
) -> bool {
    matches!(
        app_id,
        Some("org.hyprcontrol" | "org.PulseAudio.pavucontrol")
    ) || matches!(node_name, Some("hyprcontrol-meter" | "Peak detect"))
        || (is_passive && !has_app_name)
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
    /// Switch the `PipeWire` audio profile for a connected Bluetooth device.
    BtSetAudioProfile {
        /// Device MAC address.
        address: String,
        /// `PipeWire` profile index passed to `set_param(ParamType::Profile, ...)`.
        profile_index: u32,
    },
    /// Force an immediate battery and power profile refresh.
    BatteryRefresh,
    /// Switch the active system power profile.
    PowerProfileSet(String),
    /// Force an immediate `PipeWire` audio snapshot refresh.
    AudioRefresh,
    /// Update which audio items have passive peak meter streams attached.
    AudioSetMeterScope(AudioMeterScope),
    /// Set volume (`0..=150%`) for an output device (`Audio/Sink`).
    AudioSetSinkVolume {
        /// Target sink node ID.
        id: u32,
        /// Volume percentage (`0..=150`).
        volume_percent: u16,
    },
    /// Set mute state for an output device (`Audio/Sink`).
    AudioSetSinkMute {
        /// Target sink node ID.
        id: u32,
        /// Whether the sink should be muted.
        muted: bool,
    },
    /// Set the system default output device by `node.name`.
    AudioSetDefaultSink(String),
    /// Set volume (`0..=150%`) for an input device (`Audio/Source`).
    AudioSetSourceVolume {
        /// Target source node ID.
        id: u32,
        /// Volume percentage (`0..=150`).
        volume_percent: u16,
    },
    /// Set mute state for an input device (`Audio/Source`).
    AudioSetSourceMute {
        /// Target source node ID.
        id: u32,
        /// Whether the source should be muted.
        muted: bool,
    },
    /// Set the system default input device by `node.name`.
    AudioSetDefaultSource(String),
    /// Set volume (`0..=150%`) for a playback application stream.
    AudioSetPlaybackStreamVolume {
        /// Target playback stream node ID.
        id: u32,
        /// Volume percentage (`0..=150`).
        volume_percent: u16,
    },
    /// Set mute state for a playback application stream.
    AudioSetPlaybackStreamMute {
        /// Target playback stream node ID.
        id: u32,
        /// Whether the stream should be muted.
        muted: bool,
    },
    /// Route a playback application stream to a specific output device by `object.serial`.
    AudioMovePlaybackStream {
        /// Target playback stream node ID.
        stream_id: u32,
        /// Destination sink `object.serial`.
        sink_serial: u64,
    },
    /// Set volume (`0..=150%`) for a recording application stream.
    AudioSetRecordingStreamVolume {
        /// Target recording stream node ID.
        id: u32,
        /// Volume percentage (`0..=150`).
        volume_percent: u16,
    },
    /// Set mute state for a recording application stream.
    AudioSetRecordingStreamMute {
        /// Target recording stream node ID.
        id: u32,
        /// Whether the stream should be muted.
        muted: bool,
    },
    /// Route a recording application stream to a specific input device by `object.serial`.
    AudioMoveRecordingStream {
        /// Target recording stream node ID.
        stream_id: u32,
        /// Destination source `object.serial`.
        source_serial: u64,
    },
    /// Switch the active `PipeWire` profile for an audio card (`PipeWire:Interface:Device`).
    AudioSetCardProfile {
        /// `PipeWire` device global ID.
        device_id: u32,
        /// Target `PipeWire` profile index.
        profile_index: u32,
    },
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
    /// Updated native `PipeWire` audio snapshot.
    AudioUpdated(Box<AudioSnapshot>),
    /// Updated live peak meter levels (`0.0..=1.0`).
    AudioLevelsUpdated(Box<AudioLevels>),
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
            filter_bluetooth_devices, parse_bluez_card_mac, sort_bluetooth_audio_profiles,
            sort_bluetooth_devices,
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
        fn parses_bluez_card_mac_filtering_non_bluez_and_invalid_macs() {
            assert_eq!(
                parse_bluez_card_mac("bluez_card.24_01_6f_a1_9c_b6"),
                Some("24:01:6F:A1:9C:B6".to_owned())
            );
            assert_eq!(
                parse_bluez_card_mac("bluez_card.24_01_6F_A1_9C_B7.1"),
                Some("24:01:6F:A1:9C:B7".to_owned())
            );
            assert_eq!(parse_bluez_card_mac("bluez_card.invalid_mac"), None);
            assert_eq!(parse_bluez_card_mac("alsa_card.pci-0000_00_1f.3"), None);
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

    mod audio_models {
        use crate::models::{
            AudioCardItem, AudioDeviceItem, AudioStreamItem, BluetoothAudioProfile,
            PEAK_DECAY_STEP, decay_peak_level, is_internal_audio_stream,
            parse_default_metadata_node_name, percent_to_pipewire_linear,
            pipewire_linear_to_percent, sort_audio_cards, sort_audio_devices, sort_audio_streams,
        };

        #[test]
        fn converts_cubic_pipewire_volume_both_ways() {
            assert_eq!(pipewire_linear_to_percent(-1.0), 0);
            assert_eq!(pipewire_linear_to_percent(f32::NAN), 0);
            assert_eq!(pipewire_linear_to_percent(0.0), 0);
            assert_eq!(pipewire_linear_to_percent(0.512), 80);
            assert_eq!(pipewire_linear_to_percent(1.0), 100);
            assert_eq!(pipewire_linear_to_percent(3.375), 150);
            assert_eq!(pipewire_linear_to_percent(9.0), 150);

            assert!((percent_to_pipewire_linear(0) - 0.0).abs() < 1e-6);
            assert!((percent_to_pipewire_linear(80) - 0.512).abs() < 1e-4);
            assert!((percent_to_pipewire_linear(100) - 1.0).abs() < 1e-6);
            assert!((percent_to_pipewire_linear(150) - 3.375).abs() < 1e-4);
            assert!((percent_to_pipewire_linear(200) - 3.375).abs() < 1e-4);
        }

        #[test]
        fn decays_peak_levels_with_instant_attack() {
            assert!((decay_peak_level(0.1, 0.9) - 0.9).abs() < 1e-6);
            assert!((decay_peak_level(0.5, 0.2) - (0.5 - PEAK_DECAY_STEP)).abs() < 1e-6);
            assert_eq!(decay_peak_level(0.02, 0.0), 0.0);
            assert_eq!(decay_peak_level(f32::NAN, 0.0), 0.0);
        }

        #[test]
        fn parses_default_metadata_json_and_raw_strings() {
            assert_eq!(
                parse_default_metadata_node_name(r#"{"name":"alsa_output.speaker"}"#),
                Some("alsa_output.speaker".to_owned())
            );
            assert_eq!(
                parse_default_metadata_node_name("alsa_input.mic"),
                Some("alsa_input.mic".to_owned())
            );
            assert_eq!(parse_default_metadata_node_name("   "), None);
        }

        #[test]
        fn sorts_devices_stably_by_description_and_id() {
            let mut devs = vec![
                AudioDeviceItem {
                    id: 9,
                    serial: 9,
                    name: "b".to_owned(),
                    description: "Speaker".to_owned(),
                    active_route: None,
                    volume_percent: 100,
                    channel_count: 2,
                    muted: false,
                    is_default: true,
                    card_id: None,
                },
                AudioDeviceItem {
                    id: 4,
                    serial: 4,
                    name: "a".to_owned(),
                    description: "hdmi 1".to_owned(),
                    active_route: None,
                    volume_percent: 100,
                    channel_count: 2,
                    muted: false,
                    is_default: false,
                    card_id: None,
                },
            ];
            sort_audio_devices(&mut devs);
            let ids: Vec<u32> = devs.iter().map(|d| d.id).collect();
            assert_eq!(ids, vec![4, 9]);
        }

        #[test]
        fn sorts_audio_cards_and_finds_active_profile() {
            let mut cards = vec![
                AudioCardItem {
                    id: 87,
                    name: "alsa_card.pci-0000_01_00.1".to_owned(),
                    description: "AD107 HDMI".to_owned(),
                    profiles: vec![BluetoothAudioProfile {
                        index: 1,
                        description: "Digital Stereo".to_owned(),
                        active: true,
                        available: true,
                        priority: 5900,
                    }],
                },
                AudioCardItem {
                    id: 84,
                    name: "alsa_card.pci-0000_00_1f.3".to_owned(),
                    description: "600/700 Series HD Audio".to_owned(),
                    profiles: Vec::new(),
                },
            ];
            sort_audio_cards(&mut cards);
            let ids: Vec<u32> = cards.iter().map(|c| c.id).collect();
            assert_eq!(ids, vec![84, 87]);
            assert_eq!(cards[1].active_profile().map(|p| p.index), Some(1));
            assert_eq!(cards[0].active_profile(), None);
        }

        #[test]
        fn sorts_streams_running_first_then_app_name() {
            let mut streams = vec![
                AudioStreamItem {
                    id: 3,
                    serial: 3,
                    app_name: "Alpha".to_owned(),
                    media_name: None,
                    device_id: None,
                    volume_percent: 100,
                    channel_count: 2,
                    muted: false,
                    paused: true,
                },
                AudioStreamItem {
                    id: 2,
                    serial: 2,
                    app_name: "Zeta".to_owned(),
                    media_name: None,
                    device_id: None,
                    volume_percent: 100,
                    channel_count: 2,
                    muted: false,
                    paused: false,
                },
            ];
            sort_audio_streams(&mut streams);
            let ids: Vec<u32> = streams.iter().map(|s| s.id).collect();
            assert_eq!(ids, vec![2, 3]);
        }

        #[test]
        fn filters_internal_audio_streams() {
            assert!(is_internal_audio_stream(
                Some("org.hyprcontrol"),
                Some("hyprcontrol-meter"),
                true,
                false
            ));
            assert!(is_internal_audio_stream(
                None,
                Some("Peak detect"),
                false,
                true
            ));
            assert!(is_internal_audio_stream(
                None,
                Some("capture.rnnoise_source"),
                true,
                false
            ));
            assert!(!is_internal_audio_stream(
                None,
                Some("Google Chrome"),
                false,
                true
            ));
        }
    }
}
