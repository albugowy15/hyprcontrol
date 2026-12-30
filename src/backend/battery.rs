//! Battery telemetry (`UPower` D-Bus + sysfs fallback) and power profile switching
//! (`asusctl` CLI with `powerprofilesdaemon` System D-Bus fallback).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use tokio::process::Command;
use tokio::sync::mpsc;
use zbus::zvariant::OwnedObjectPath;
use zbus::{Connection, Proxy};

use crate::backend::traits::{BackendError, BatteryError, BatteryReader, PowerProfileProvider};
use crate::models::{
    BackendEvent, BatteryMetrics, BatterySnapshot, BatteryStatus, PowerProfileBackendKind,
    PowerProfileState, compute_health_percent, compute_time_to_empty_secs,
    compute_time_to_full_secs, parse_asusctl_profile_get, parse_asusctl_profile_list,
    profile_info_from_id,
};

/// Periodic telemetry refresh interval.
const REFRESH_INTERVAL: Duration = Duration::from_secs(3);

/// Internal command subset routed to [`BatteryService`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatteryCommand {
    /// Force an immediate refresh of battery metrics and power profiles.
    Refresh,
    /// Switch the active system power profile.
    SetProfile(String),
}

// ---------------------------------------------------------------------------
// Sysfs Battery Reader
// ---------------------------------------------------------------------------

/// Reads battery telemetry directly from `/sys/class/power_supply` (or an injected root).
#[derive(Clone, Debug)]
pub struct SysfsBatteryReader {
    root: PathBuf,
}

impl Default for SysfsBatteryReader {
    fn default() -> Self {
        Self {
            root: PathBuf::from("/sys/class/power_supply"),
        }
    }
}

impl SysfsBatteryReader {
    /// Creates a reader targeting a custom power supply directory (useful for tests).
    #[must_use]
    pub fn with_root(root: PathBuf) -> Self {
        Self { root }
    }

    fn find_battery_dir(&self) -> Option<PathBuf> {
        let entries = fs::read_dir(&self.root).ok()?;
        let mut candidates: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|path| {
                read_trimmed(path.join("type")).as_deref() == Some("Battery")
                    && read_trimmed(path.join("present")).as_deref() != Some("0")
            })
            .collect();
        candidates.sort();
        candidates.into_iter().next()
    }

    /// Synchronously reads battery metrics from sysfs.
    ///
    /// # Errors
    ///
    /// Returns [`BatteryError::Unavailable`] if no battery directory exists.
    pub fn read_sync(&self) -> Result<BatteryMetrics, BatteryError> {
        let dir = self
            .find_battery_dir()
            .ok_or_else(|| BatteryError::Unavailable("no battery found in sysfs".to_owned()))?;

        let voltage_uv = read_u64(dir.join("voltage_now"));
        let energy_now_uwh = read_u64(dir.join("energy_now")).or_else(|| {
            let charge = read_u64(dir.join("charge_now"))?;
            let voltage = voltage_uv?;
            u64::try_from(u128::from(charge) * u128::from(voltage) / 1_000_000).ok()
        });
        let energy_full_uwh = read_u64(dir.join("energy_full")).or_else(|| {
            let charge = read_u64(dir.join("charge_full"))?;
            let voltage = voltage_uv?;
            u64::try_from(u128::from(charge) * u128::from(voltage) / 1_000_000).ok()
        });
        let energy_design_uwh = read_u64(dir.join("energy_full_design")).or_else(|| {
            let charge = read_u64(dir.join("charge_full_design"))?;
            let voltage = voltage_uv?;
            u64::try_from(u128::from(charge) * u128::from(voltage) / 1_000_000).ok()
        });
        let power_now_uw = read_u64(dir.join("power_now")).or_else(|| {
            let current = read_u64(dir.join("current_now"))?;
            let voltage = voltage_uv?;
            u64::try_from(u128::from(current) * u128::from(voltage) / 1_000_000).ok()
        });

        let percentage = read_u64(dir.join("capacity"))
            .map(u64_to_f64)
            .or_else(|| {
                let now = u64_to_f64(energy_now_uwh?);
                let full = u64_to_f64(energy_full_uwh?);
                (full > 0.0).then_some((now / full * 100.0).clamp(0.0, 100.0))
            })
            .unwrap_or(0.0);

        let charge_limit_percent =
            read_u64(dir.join("charge_control_end_threshold")).and_then(|v| u8::try_from(v).ok());
        let cycle_count = read_u64(dir.join("cycle_count")).and_then(|v| u32::try_from(v).ok());

        let raw_status = read_trimmed(dir.join("status"));
        let status = match raw_status.as_deref() {
            Some("Charging") => BatteryStatus::Charging,
            Some("Discharging") => BatteryStatus::Discharging,
            Some("Full") => BatteryStatus::Full,
            Some("Not charging") => {
                if let Some(limit) = charge_limit_percent
                    && percentage + 1.0 >= f64::from(limit)
                {
                    BatteryStatus::Limited
                } else {
                    BatteryStatus::Full
                }
            }
            _ => BatteryStatus::Unknown,
        };

        let time_remaining_secs = match (status, energy_now_uwh, energy_full_uwh, power_now_uw) {
            (BatteryStatus::Discharging, Some(now), _, Some(power)) => {
                compute_time_to_empty_secs(now, power)
            }
            (BatteryStatus::Charging, Some(now), Some(full), Some(power)) => {
                compute_time_to_full_secs(now, full, power)
            }
            _ => None,
        };

        let full_wh = energy_full_uwh.map(|uwh| u64_to_f64(uwh) / 1_000_000.0);
        let design_wh = energy_design_uwh.map(|uwh| u64_to_f64(uwh) / 1_000_000.0);
        let health_percent = match (full_wh, design_wh) {
            (Some(full), Some(design)) => compute_health_percent(full, design),
            _ => None,
        };

        Ok(BatteryMetrics {
            present: true,
            percentage,
            status,
            time_remaining_secs,
            health_percent,
            energy_full_wh: full_wh,
            energy_full_design_wh: design_wh,
            cycle_count,
            charge_limit_percent,
        })
    }
}

impl BatteryReader for SysfsBatteryReader {
    fn read_metrics(
        &self,
    ) -> impl std::future::Future<Output = Result<BatteryMetrics, BackendError>> + Send {
        std::future::ready(self.read_sync().map_err(Into::into))
    }
}

// ---------------------------------------------------------------------------
// Hybrid UPower + sysfs Battery Reader
// ---------------------------------------------------------------------------

/// Combines `UPower` D-Bus telemetry with [`SysfsBatteryReader`] fallbacks.
pub struct HybridBatteryReader {
    conn: Option<Connection>,
    device_path: Option<OwnedObjectPath>,
    sysfs: SysfsBatteryReader,
}

impl HybridBatteryReader {
    /// Connects to `UPower` on System D-Bus if available, otherwise falls back to sysfs.
    pub async fn connect_system() -> Self {
        let sysfs = SysfsBatteryReader::default();
        let Ok(conn) = Connection::system().await else {
            return Self {
                conn: None,
                device_path: None,
                sysfs,
            };
        };
        let device_path = find_upower_battery_path(&conn).await;
        Self {
            conn: Some(conn),
            device_path,
            sysfs,
        }
    }

    /// Returns the System D-Bus connection and battery object path when available.
    #[must_use]
    pub fn upower_target(&self) -> Option<(&Connection, &OwnedObjectPath)> {
        Some((self.conn.as_ref()?, self.device_path.as_ref()?))
    }

    async fn read_upower(&self) -> Option<BatteryMetrics> {
        let (conn, path) = self.upower_target()?;
        let proxy = Proxy::new(
            conn,
            "org.freedesktop.UPower",
            path.as_str(),
            "org.freedesktop.UPower.Device",
        )
        .await
        .ok()?;

        let present = proxy
            .get_property::<bool>("IsPresent")
            .await
            .unwrap_or(true);
        let percentage = proxy.get_property::<f64>("Percentage").await.ok()?;
        let state = proxy.get_property::<u32>("State").await.unwrap_or(0);
        let time_to_empty = proxy.get_property::<i64>("TimeToEmpty").await.unwrap_or(0);
        let time_to_full = proxy.get_property::<i64>("TimeToFull").await.unwrap_or(0);
        let energy_full_wh = proxy
            .get_property::<f64>("EnergyFull")
            .await
            .ok()
            .filter(|v| *v > 0.0);
        let energy_full_design_wh = proxy
            .get_property::<f64>("EnergyFullDesign")
            .await
            .ok()
            .filter(|v| *v > 0.0);
        let capacity = proxy
            .get_property::<f64>("Capacity")
            .await
            .ok()
            .filter(|v| *v > 0.0);
        let cycle_count = proxy
            .get_property::<i32>("ChargeCycles")
            .await
            .ok()
            .and_then(|c| u32::try_from(c).ok());
        let charge_limit_percent = proxy
            .get_property::<u32>("ChargeEndThreshold")
            .await
            .ok()
            .and_then(|v| (v > 0 && v <= 100).then_some(v))
            .and_then(|v| u8::try_from(v).ok());

        let status = match state {
            1 => BatteryStatus::Charging,
            2 => BatteryStatus::Discharging,
            4 => BatteryStatus::Full,
            5 => BatteryStatus::Limited,
            _ => BatteryStatus::Unknown,
        };

        // CONTEXT: UPower often reports TimeToEmpty/TimeToFull == 0 immediately after unplugging AC.
        let time_remaining_secs = match status {
            BatteryStatus::Discharging => u64::try_from(time_to_empty).ok().filter(|v| *v > 0),
            BatteryStatus::Charging => u64::try_from(time_to_full).ok().filter(|v| *v > 0),
            _ => None,
        };

        let health_percent = capacity.or_else(|| match (energy_full_wh, energy_full_design_wh) {
            (Some(full), Some(design)) => compute_health_percent(full, design),
            _ => None,
        });

        Some(BatteryMetrics {
            present,
            percentage,
            status,
            time_remaining_secs,
            health_percent,
            energy_full_wh,
            energy_full_design_wh,
            cycle_count,
            charge_limit_percent,
        })
    }
}

impl BatteryReader for HybridBatteryReader {
    async fn read_metrics(&self) -> Result<BatteryMetrics, BackendError> {
        let sysfs_metrics = self.sysfs.read_sync().ok();
        let upower_metrics = self.read_upower().await;

        match (upower_metrics, sysfs_metrics) {
            (Some(mut up), Some(sf)) => {
                if up.time_remaining_secs.is_none() {
                    up.time_remaining_secs = sf.time_remaining_secs;
                }
                if up.health_percent.is_none() {
                    up.health_percent = sf.health_percent;
                }
                if up.energy_full_wh.is_none() {
                    up.energy_full_wh = sf.energy_full_wh;
                }
                if up.energy_full_design_wh.is_none() {
                    up.energy_full_design_wh = sf.energy_full_design_wh;
                }
                if up.cycle_count.is_none() {
                    up.cycle_count = sf.cycle_count;
                }
                if up.charge_limit_percent.is_none() {
                    up.charge_limit_percent = sf.charge_limit_percent;
                }
                if up.status == BatteryStatus::Unknown {
                    up.status = sf.status;
                }
                Ok(up)
            }
            (Some(up), None) => Ok(up),
            (None, Some(sf)) => Ok(sf),
            (None, None) => Err(BatteryError::Unavailable(
                "no battery found via UPower or sysfs".to_owned(),
            )
            .into()),
        }
    }
}

async fn find_upower_battery_path(conn: &Connection) -> Option<OwnedObjectPath> {
    let proxy = Proxy::new(
        conn,
        "org.freedesktop.UPower",
        "/org/freedesktop/UPower",
        "org.freedesktop.UPower",
    )
    .await
    .ok()?;
    let paths: Vec<OwnedObjectPath> = proxy.call("EnumerateDevices", &()).await.ok()?;
    for path in paths {
        let Ok(dev) = Proxy::new(
            conn,
            "org.freedesktop.UPower",
            path.as_str(),
            "org.freedesktop.UPower.Device",
        )
        .await
        else {
            continue;
        };
        let dev_type = dev.get_property::<u32>("Type").await.unwrap_or(0);
        let power_supply = dev
            .get_property::<bool>("PowerSupply")
            .await
            .unwrap_or(false);
        if dev_type == 2 && power_supply {
            return Some(path);
        }
    }
    OwnedObjectPath::try_from("/org/freedesktop/UPower/devices/DisplayDevice").ok()
}

// ---------------------------------------------------------------------------
// Power Profile Providers (asusctl -> powerprofilesdaemon -> Unavailable)
// ---------------------------------------------------------------------------

/// Controls ASUS laptop power profiles via the `asusctl` CLI.
#[derive(Clone, Debug, Default)]
pub struct AsusctlProfileProvider;

impl AsusctlProfileProvider {
    async fn run_cmd(args: &[&str]) -> Result<String, BatteryError> {
        let output = Command::new("asusctl")
            .args(args)
            .output()
            .await
            .map_err(|err| BatteryError::Profile(format!("asusctl failed: {err}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(BatteryError::Profile(format!(
                "asusctl exited with {}: {}",
                output.status,
                stderr.trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    async fn is_available(&self) -> bool {
        Self::run_cmd(&["profile", "list"])
            .await
            .is_ok_and(|out| !parse_asusctl_profile_list(&out).is_empty())
    }
}

impl PowerProfileProvider for AsusctlProfileProvider {
    fn kind(&self) -> PowerProfileBackendKind {
        PowerProfileBackendKind::Asusctl
    }

    async fn read_state(&self) -> Result<PowerProfileState, BackendError> {
        let list_out = Self::run_cmd(&["profile", "list"]).await?;
        let get_out = Self::run_cmd(&["profile", "get"]).await?;
        let available_profiles = parse_asusctl_profile_list(&list_out)
            .into_iter()
            .map(|id| profile_info_from_id(&id))
            .collect();
        let parsed = parse_asusctl_profile_get(&get_out);
        Ok(PowerProfileState {
            backend: PowerProfileBackendKind::Asusctl,
            active_profile: parsed.active,
            available_profiles,
            ac_profile: parsed.ac,
            battery_profile: parsed.battery,
        })
    }

    async fn set_profile(&self, profile: &str) -> Result<(), BackendError> {
        let _ = Self::run_cmd(&["profile", "set", profile]).await?;
        Ok(())
    }
}

/// Controls system power profiles via `power-profiles-daemon` on System D-Bus.
#[derive(Clone)]
pub struct PowerProfilesDaemonProvider {
    conn: Connection,
    bus_name: &'static str,
    object_path: &'static str,
}

impl PowerProfilesDaemonProvider {
    /// Probes `org.freedesktop.UPower.PowerProfiles`, then legacy `net.hadess.PowerProfiles`.
    pub async fn probe() -> Option<Self> {
        let conn = Connection::system().await.ok()?;
        let candidates = [
            (
                "org.freedesktop.UPower.PowerProfiles",
                "/org/freedesktop/UPower/PowerProfiles",
            ),
            ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
        ];
        for (bus_name, object_path) in candidates {
            let Ok(proxy) = Proxy::new(&conn, bus_name, object_path, bus_name).await else {
                continue;
            };
            if proxy.get_property::<String>("ActiveProfile").await.is_ok() {
                return Some(Self {
                    conn,
                    bus_name,
                    object_path,
                });
            }
        }
        None
    }
}

impl PowerProfileProvider for PowerProfilesDaemonProvider {
    fn kind(&self) -> PowerProfileBackendKind {
        PowerProfileBackendKind::PowerProfilesDaemon
    }

    async fn read_state(&self) -> Result<PowerProfileState, BackendError> {
        let proxy = Proxy::new(&self.conn, self.bus_name, self.object_path, self.bus_name)
            .await
            .map_err(|err| BatteryError::Profile(err.to_string()))?;
        let active = proxy.get_property::<String>("ActiveProfile").await.ok();
        let raw_profiles: Vec<HashMap<String, zbus::zvariant::OwnedValue>> =
            proxy.get_property("Profiles").await.unwrap_or_default();
        let mut available_profiles = Vec::new();
        for entry in raw_profiles {
            if let Some(val) = entry.get("Profile")
                && let Ok(id) = <&str>::try_from(val)
            {
                available_profiles.push(profile_info_from_id(id));
            }
        }
        Ok(PowerProfileState {
            backend: PowerProfileBackendKind::PowerProfilesDaemon,
            active_profile: active,
            available_profiles,
            ac_profile: None,
            battery_profile: None,
        })
    }

    async fn set_profile(&self, profile: &str) -> Result<(), BackendError> {
        let proxy = Proxy::new(&self.conn, self.bus_name, self.object_path, self.bus_name)
            .await
            .map_err(|err| BatteryError::Profile(err.to_string()))?;
        proxy
            .set_property("ActiveProfile", profile)
            .await
            .map_err(|err| BatteryError::Profile(err.to_string()).into())
    }
}

/// Fallback provider when neither `asusctl` nor `powerprofilesdaemon` is present.
#[derive(Copy, Clone, Debug, Default)]
pub struct UnavailableProfileProvider;

impl PowerProfileProvider for UnavailableProfileProvider {
    fn kind(&self) -> PowerProfileBackendKind {
        PowerProfileBackendKind::Unavailable
    }

    fn read_state(
        &self,
    ) -> impl std::future::Future<Output = Result<PowerProfileState, BackendError>> + Send {
        std::future::ready(Ok(PowerProfileState {
            backend: PowerProfileBackendKind::Unavailable,
            ..PowerProfileState::default()
        }))
    }

    fn set_profile(
        &self,
        _profile: &str,
    ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
        std::future::ready(Err(BatteryError::Profile(
            "no power profile daemon available".to_owned(),
        )
        .into()))
    }
}

/// Statically dispatched power profile provider selected at runtime.
pub enum ResolvedProfileProvider {
    /// `asusctl` CLI provider.
    Asusctl(AsusctlProfileProvider),
    /// `powerprofilesdaemon` System D-Bus provider.
    PowerProfilesDaemon(PowerProfilesDaemonProvider),
    /// No provider available.
    Unavailable(UnavailableProfileProvider),
}

impl ResolvedProfileProvider {
    /// Probes `asusctl` first, then `powerprofilesdaemon`, then falls back to `Unavailable`.
    pub async fn probe() -> Self {
        let asusctl = AsusctlProfileProvider;
        if asusctl.is_available().await {
            return Self::Asusctl(asusctl);
        }
        if let Some(ppd) = PowerProfilesDaemonProvider::probe().await {
            return Self::PowerProfilesDaemon(ppd);
        }
        Self::Unavailable(UnavailableProfileProvider)
    }
}

impl PowerProfileProvider for ResolvedProfileProvider {
    fn kind(&self) -> PowerProfileBackendKind {
        match self {
            Self::Asusctl(p) => p.kind(),
            Self::PowerProfilesDaemon(p) => p.kind(),
            Self::Unavailable(p) => p.kind(),
        }
    }

    async fn read_state(&self) -> Result<PowerProfileState, BackendError> {
        match self {
            Self::Asusctl(p) => p.read_state().await,
            Self::PowerProfilesDaemon(p) => p.read_state().await,
            Self::Unavailable(p) => p.read_state().await,
        }
    }

    async fn set_profile(&self, profile: &str) -> Result<(), BackendError> {
        match self {
            Self::Asusctl(p) => p.set_profile(profile).await,
            Self::PowerProfilesDaemon(p) => p.set_profile(profile).await,
            Self::Unavailable(p) => p.set_profile(profile).await,
        }
    }
}

// ---------------------------------------------------------------------------
// Battery Service Orchestrator
// ---------------------------------------------------------------------------

/// Orchestrates battery telemetry refreshes and power profile switches.
pub struct BatteryService<R: BatteryReader, P: PowerProfileProvider> {
    reader: Arc<R>,
    profiles: Arc<P>,
    event_tx: async_channel::Sender<BackendEvent>,
    switching_profile: Option<String>,
    last_snapshot: BatterySnapshot,
}

impl<R: BatteryReader, P: PowerProfileProvider> BatteryService<R, P> {
    /// Creates a new [`BatteryService`].
    #[must_use]
    pub fn new(
        reader: Arc<R>,
        profiles: Arc<P>,
        event_tx: async_channel::Sender<BackendEvent>,
    ) -> Self {
        Self {
            reader,
            profiles,
            event_tx,
            switching_profile: None,
            last_snapshot: BatterySnapshot::default(),
        }
    }

    /// Reads both battery metrics and power profile state, emitting [`BackendEvent::BatteryUpdated`].
    pub async fn refresh(&mut self, error_override: Option<String>) {
        let mut errors = Vec::new();
        if let Some(msg) = error_override {
            errors.push(msg);
        }

        let metrics = match self.reader.read_metrics().await {
            Ok(m) => m,
            Err(err) => {
                errors.push(err.to_string());
                self.last_snapshot.metrics.clone()
            }
        };

        let profiles = match self.profiles.read_state().await {
            Ok(p) => p,
            Err(err) => {
                errors.push(err.to_string());
                self.last_snapshot.profiles.clone()
            }
        };

        let snap = BatterySnapshot {
            metrics,
            profiles,
            switching_profile: self.switching_profile.clone(),
            error: (!errors.is_empty()).then(|| errors.join(" · ")),
        };
        self.last_snapshot = snap.clone();
        let _ = self
            .event_tx
            .send(BackendEvent::BatteryUpdated(Box::new(snap)))
            .await;
    }

    /// Handles a single [`BatteryCommand`].
    pub async fn handle_command(&mut self, cmd: BatteryCommand) {
        match cmd {
            BatteryCommand::Refresh => self.refresh(None).await,
            BatteryCommand::SetProfile(profile) => {
                self.switching_profile = Some(profile.clone());
                self.last_snapshot.switching_profile = Some(profile.clone());
                let _ = self
                    .event_tx
                    .send(BackendEvent::BatteryUpdated(Box::new(
                        self.last_snapshot.clone(),
                    )))
                    .await;

                let error = self
                    .profiles
                    .set_profile(&profile)
                    .await
                    .err()
                    .map(|e| e.to_string());
                self.switching_profile = None;
                self.refresh(error).await;
            }
        }
    }
}

/// Runs the production Battery & Power worker loop on the Tokio runtime.
pub async fn run_battery_worker(
    mut cmd_rx: mpsc::UnboundedReceiver<BatteryCommand>,
    event_tx: async_channel::Sender<BackendEvent>,
) {
    let reader = Arc::new(HybridBatteryReader::connect_system().await);
    let profiles = Arc::new(ResolvedProfileProvider::probe().await);

    let mut signal_stream = if let Some((conn, path)) = reader.upower_target() {
        match Proxy::new(
            conn,
            "org.freedesktop.UPower",
            path.as_str(),
            "org.freedesktop.DBus.Properties",
        )
        .await
        {
            Ok(proxy) => proxy.receive_signal("PropertiesChanged").await.ok(),
            Err(_) => None,
        }
    } else {
        None
    };

    let mut service = BatteryService::new(Arc::clone(&reader), Arc::clone(&profiles), event_tx);
    service.refresh(None).await;

    let mut interval = tokio::time::interval(REFRESH_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    interval.tick().await;

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { break };
                service.handle_command(cmd).await;
            }
            sig = async {
                match signal_stream.as_mut() {
                    Some(stream) => stream.next().await,
                    None => std::future::pending().await,
                }
            } => {
                if sig.is_some() {
                    service.refresh(None).await;
                } else {
                    signal_stream = None;
                }
            }
            _ = interval.tick() => {
                service.refresh(None).await;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Internal file parsing helpers
// ---------------------------------------------------------------------------

fn read_trimmed(path: impl AsRef<Path>) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn read_u64(path: impl AsRef<Path>) -> Option<u64> {
    read_trimmed(path)?.parse::<u64>().ok()
}

#[expect(
    clippy::cast_precision_loss,
    reason = "sysfs energy/capacity values are far below f64 precision limits for display"
)]
fn u64_to_f64(value: u64) -> f64 {
    value as f64
}

#[cfg(test)]
mod tests {
    mod sysfs_reader {
        use std::fs;
        use std::time::{SystemTime, UNIX_EPOCH};

        use crate::backend::battery::SysfsBatteryReader;
        use crate::models::BatteryStatus;

        fn temp_dir(label: &str) -> std::path::PathBuf {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            std::env::temp_dir().join(format!("hyprcontrol-sysfs-{label}-{nanos}"))
        }

        #[test]
        fn reads_energy_based_battery_with_charge_limit() {
            let root = temp_dir("energy");
            let bat = root.join("BAT0");
            assert!(fs::create_dir_all(&bat).is_ok());
            let files = [
                ("type", "Battery"),
                ("present", "1"),
                ("status", "Not charging"),
                ("capacity", "80"),
                ("energy_now", "41860000"),
                ("energy_full", "52326000"),
                ("energy_full_design", "63041000"),
                ("power_now", "0"),
                ("cycle_count", "373"),
                ("charge_control_end_threshold", "80"),
            ];
            for (name, content) in files {
                assert!(fs::write(bat.join(name), content).is_ok());
            }

            let reader = SysfsBatteryReader::with_root(root.clone());
            let metrics = reader.read_sync();
            let _ = fs::remove_dir_all(&root);

            assert!(metrics.is_ok());
            if let Ok(m) = metrics {
                assert_eq!(m.status, BatteryStatus::Limited);
                assert_eq!(m.cycle_count, Some(373));
                assert_eq!(m.charge_limit_percent, Some(80));
                assert!(m.health_percent.is_some_and(|h| (h - 83.0).abs() < 0.2));
            }
        }

        #[test]
        fn reads_charge_based_battery_and_computes_eta() {
            let root = temp_dir("charge");
            let bat = root.join("BAT1");
            assert!(fs::create_dir_all(&bat).is_ok());
            let files = [
                ("type", "Battery"),
                ("present", "1"),
                ("status", "Discharging"),
                ("capacity", "50"),
                ("charge_now", "2000000"),
                ("charge_full", "4000000"),
                ("charge_full_design", "4000000"),
                ("current_now", "1000000"),
                ("voltage_now", "12000000"),
            ];
            for (name, content) in files {
                assert!(fs::write(bat.join(name), content).is_ok());
            }

            let reader = SysfsBatteryReader::with_root(root.clone());
            let metrics = reader.read_sync();
            let _ = fs::remove_dir_all(&root);

            assert!(metrics.is_ok());
            if let Ok(m) = metrics {
                assert_eq!(m.status, BatteryStatus::Discharging);
                assert_eq!(m.time_remaining_secs, Some(7200));
            }
        }
    }

    mod battery_service {
        use std::sync::{Arc, Mutex};

        use crate::backend::battery::{BatteryCommand, BatteryService};
        use crate::backend::traits::{
            BackendError, BatteryError, BatteryReader, PowerProfileProvider,
        };
        use crate::models::{
            BackendEvent, BatteryMetrics, BatteryStatus, PowerProfileBackendKind,
            PowerProfileState, profile_info_from_id,
        };

        struct FakeBatteryReader;
        impl BatteryReader for FakeBatteryReader {
            fn read_metrics(
                &self,
            ) -> impl std::future::Future<Output = Result<BatteryMetrics, BackendError>> + Send
            {
                std::future::ready(Ok(BatteryMetrics {
                    present: true,
                    percentage: 78.0,
                    status: BatteryStatus::Discharging,
                    time_remaining_secs: Some(7440),
                    health_percent: Some(83.0),
                    energy_full_wh: Some(52.3),
                    energy_full_design_wh: Some(63.0),
                    cycle_count: Some(373),
                    charge_limit_percent: Some(80),
                }))
            }
        }

        struct FakeProfileProvider {
            active: Mutex<String>,
            fail_set: bool,
        }

        impl PowerProfileProvider for FakeProfileProvider {
            fn kind(&self) -> PowerProfileBackendKind {
                PowerProfileBackendKind::Asusctl
            }

            fn read_state(
                &self,
            ) -> impl std::future::Future<Output = Result<PowerProfileState, BackendError>> + Send
            {
                let active = self.active.lock().map(|g| g.clone()).ok();
                std::future::ready(Ok(PowerProfileState {
                    backend: PowerProfileBackendKind::Asusctl,
                    active_profile: active,
                    available_profiles: vec![
                        profile_info_from_id("Quiet"),
                        profile_info_from_id("Balanced"),
                        profile_info_from_id("Performance"),
                    ],
                    ac_profile: Some("Performance".to_owned()),
                    battery_profile: Some("Balanced".to_owned()),
                }))
            }

            fn set_profile(
                &self,
                profile: &str,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                let res = if self.fail_set {
                    Err(BatteryError::Profile("denied".to_owned()).into())
                } else {
                    if let Ok(mut guard) = self.active.lock() {
                        profile.clone_into(&mut guard);
                    }
                    Ok(())
                };
                std::future::ready(res)
            }
        }

        #[tokio::test]
        async fn switches_power_profile_and_emits_updated_state() {
            let reader = Arc::new(FakeBatteryReader);
            let provider = Arc::new(FakeProfileProvider {
                active: Mutex::new("Balanced".to_owned()),
                fail_set: false,
            });
            let (tx, rx) = async_channel::unbounded();
            let mut service = BatteryService::new(reader, provider, tx);

            service
                .handle_command(BatteryCommand::SetProfile("Performance".to_owned()))
                .await;

            let mut active = None;
            while let Ok(BackendEvent::BatteryUpdated(snap)) = rx.try_recv() {
                active = snap.profiles.active_profile;
            }
            assert_eq!(active.as_deref(), Some("Performance"));
        }

        #[tokio::test]
        async fn surfaces_profile_switch_error() {
            let reader = Arc::new(FakeBatteryReader);
            let provider = Arc::new(FakeProfileProvider {
                active: Mutex::new("Balanced".to_owned()),
                fail_set: true,
            });
            let (tx, rx) = async_channel::unbounded();
            let mut service = BatteryService::new(reader, provider, tx);

            service
                .handle_command(BatteryCommand::SetProfile("Performance".to_owned()))
                .await;

            let mut error = None;
            while let Ok(BackendEvent::BatteryUpdated(snap)) = rx.try_recv() {
                error = snap.error;
            }
            assert_eq!(
                error.as_deref(),
                Some("power profile operation failed: denied")
            );
        }
    }
}
