//! Wi-Fi backend built on `nmrs 3.5.13` with a testable [`WifiService`] layer.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use nmrs::{ConnectByUuidConfig, Network, NetworkManager, WifiSecurity};
use tokio::sync::mpsc;

use crate::backend::traits::{BackendError, WifiAdapter, WifiError};
use crate::models::{
    BackendEvent, WifiNetworkItem, WifiRadioState, WifiSecurityKind, WifiSnapshot,
    sort_wifi_networks,
};

/// Debounce delay coalescing bursts of `NetworkManager` D-Bus signals.
const DEBOUNCE_DELAY: Duration = Duration::from_millis(150);

/// Internal command subset routed to [`WifiService`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WifiCommand {
    /// Request a fresh scan.
    Scan,
    /// Enable or disable the Wi-Fi radio.
    SetEnabled(bool),
    /// Connect to an SSID with an optional PSK.
    Connect {
        /// Network SSID.
        ssid: String,
        /// Wireless interface name.
        interface: String,
        /// Optional pre-shared key.
        password: Option<String>,
    },
    /// Disconnect the active Wi-Fi interface.
    Disconnect {
        /// Optional target interface.
        interface: Option<String>,
    },
    /// Forget a saved Wi-Fi connection profile.
    Forget {
        /// Network SSID.
        ssid: String,
    },
}

/// Production [`WifiAdapter`] backed by `NetworkManager` via `nmrs`.
pub struct NmrsWifiAdapter {
    nm: NetworkManager,
}

impl NmrsWifiAdapter {
    /// Connects to `NetworkManager` over the System D-Bus.
    ///
    /// # Errors
    ///
    /// Returns [`WifiError::Unavailable`] if `NetworkManager` cannot be reached.
    pub async fn connect_system() -> Result<Self, WifiError> {
        let nm = NetworkManager::new()
            .await
            .map_err(|err| WifiError::Unavailable(err.to_string()))?;
        Ok(Self { nm })
    }

    /// Returns a reference to the underlying `nmrs` client.
    #[must_use]
    pub fn client(&self) -> &NetworkManager {
        &self.nm
    }
}

fn classify_security(net: &Network) -> WifiSecurityKind {
    if net.is_eap || net.security_features.is_enterprise() {
        WifiSecurityKind::WpaEap
    } else if net.security_features.is_wpa3() {
        WifiSecurityKind::Wpa3
    } else if net.secured || net.is_psk || !net.security_features.is_open() {
        WifiSecurityKind::Wpa2
    } else {
        WifiSecurityKind::Open
    }
}

fn deduplicate_networks(raw: Vec<Network>) -> Vec<WifiNetworkItem> {
    let mut by_ssid: HashMap<String, WifiNetworkItem> = HashMap::new();
    for net in raw {
        let ssid = net.ssid.trim();
        if ssid.is_empty() || ssid == "<Hidden Network>" {
            continue;
        }
        let candidate = WifiNetworkItem {
            ssid: ssid.to_owned(),
            interface: net.device.clone(),
            strength: net.strength.unwrap_or(0),
            frequency_mhz: net.frequency,
            security: classify_security(&net),
            is_active: net.is_active,
            is_known: net.known,
        };
        match by_ssid.get_mut(&candidate.ssid) {
            Some(existing) => {
                let keep_new = (candidate.is_active && !existing.is_active)
                    || (candidate.is_active == existing.is_active
                        && candidate.strength > existing.strength);
                let any_active = existing.is_active || candidate.is_active;
                let any_known = existing.is_known || candidate.is_known;
                if keep_new {
                    *existing = candidate;
                }
                existing.is_active = any_active;
                existing.is_known = any_known;
            }
            None => {
                by_ssid.insert(candidate.ssid.clone(), candidate);
            }
        }
    }
    let mut networks: Vec<WifiNetworkItem> = by_ssid.into_values().collect();
    sort_wifi_networks(&mut networks);
    networks
}

impl WifiAdapter for NmrsWifiAdapter {
    async fn snapshot(&self) -> Result<WifiSnapshot, BackendError> {
        let radio_state = self
            .nm
            .wifi_state()
            .await
            .map_err(|err| WifiError::Operation(err.to_string()))?;
        let radio = WifiRadioState {
            enabled: radio_state.enabled,
            hardware_enabled: radio_state.hardware_enabled,
            present: radio_state.present,
        };
        let networks = if radio.present && radio.enabled {
            let raw = self
                .nm
                .list_networks(None)
                .await
                .map_err(|err| WifiError::Operation(err.to_string()))?;
            deduplicate_networks(raw)
        } else {
            Vec::new()
        };
        Ok(WifiSnapshot {
            radio,
            networks,
            scanning: false,
            connecting_ssid: None,
            error: None,
        })
    }

    async fn set_enabled(&self, enabled: bool) -> Result<(), BackendError> {
        self.nm
            .set_wireless_enabled(enabled)
            .await
            .map_err(|err| WifiError::Operation(err.to_string()).into())
    }

    async fn scan(&self) -> Result<(), BackendError> {
        self.nm
            .scan_networks(None)
            .await
            .map_err(|err| WifiError::Operation(err.to_string()).into())
    }

    async fn connect(
        &self,
        ssid: &str,
        interface: Option<&str>,
        password: Option<&str>,
    ) -> Result<(), BackendError> {
        if let Some(psk) = password {
            // CONTEXT: nmrs automatically upgrades WpaPsk to Sae for WPA3-only APs.
            return self
                .nm
                .connect(
                    ssid,
                    interface,
                    WifiSecurity::WpaPsk {
                        psk: psk.to_owned(),
                    },
                )
                .await
                .map_err(|err| WifiError::Operation(err.to_string()).into());
        }

        if let Some(uuid) = self
            .nm
            .get_saved_connection_uuid(ssid)
            .await
            .map_err(|err| WifiError::Operation(err.to_string()))?
        {
            let config = interface.map_or_else(ConnectByUuidConfig::default, |iface| {
                ConnectByUuidConfig::default().with_interface(iface)
            });
            return self
                .nm
                .connect_by_uuid(&uuid, config)
                .await
                .map_err(|err| WifiError::Operation(err.to_string()).into());
        }

        self.nm
            .connect(ssid, interface, WifiSecurity::Open)
            .await
            .map_err(|err| WifiError::Operation(err.to_string()).into())
    }

    async fn disconnect(&self, interface: Option<&str>) -> Result<(), BackendError> {
        self.nm
            .disconnect(interface)
            .await
            .map_err(|err| WifiError::Operation(err.to_string()).into())
    }

    async fn forget(&self, ssid: &str) -> Result<(), BackendError> {
        self.nm
            .forget(ssid)
            .await
            .map_err(|err| WifiError::Operation(err.to_string()).into())
    }
}

/// Orchestrator managing Wi-Fi commands, concurrency guards, and pushed snapshots.
pub struct WifiService<W: WifiAdapter> {
    adapter: Arc<W>,
    event_tx: async_channel::Sender<BackendEvent>,
    scanning: bool,
    connecting_ssid: Option<String>,
    last_snapshot: WifiSnapshot,
}

impl<W: WifiAdapter> WifiService<W> {
    /// Creates a new [`WifiService`] wrapping the given adapter.
    #[must_use]
    pub fn new(adapter: Arc<W>, event_tx: async_channel::Sender<BackendEvent>) -> Self {
        Self {
            adapter,
            event_tx,
            scanning: false,
            connecting_ssid: None,
            last_snapshot: WifiSnapshot::default(),
        }
    }

    /// Returns whether the last snapshot reported the Wi-Fi radio as enabled.
    #[must_use]
    pub fn is_radio_enabled(&self) -> bool {
        self.last_snapshot.radio.enabled
    }

    /// Reads a fresh snapshot from the adapter and pushes it to the UI.
    pub async fn refresh(&mut self, error_override: Option<String>) {
        match self.adapter.snapshot().await {
            Ok(mut snap) => {
                snap.scanning = self.scanning;
                snap.connecting_ssid.clone_from(&self.connecting_ssid);
                snap.error = error_override;
                self.last_snapshot = snap.clone();
                let _ = self
                    .event_tx
                    .send(BackendEvent::WifiUpdated(Box::new(snap)))
                    .await;
            }
            Err(err) => {
                self.last_snapshot.scanning = self.scanning;
                self.last_snapshot
                    .connecting_ssid
                    .clone_from(&self.connecting_ssid);
                self.last_snapshot.error = Some(error_override.unwrap_or_else(|| err.to_string()));
                let _ = self
                    .event_tx
                    .send(BackendEvent::WifiUpdated(Box::new(
                        self.last_snapshot.clone(),
                    )))
                    .await;
            }
        }
    }

    /// Handles a single [`WifiCommand`] and pushes updated state to the UI.
    pub async fn handle_command(&mut self, cmd: WifiCommand) {
        let mut error = None;
        match cmd {
            WifiCommand::Scan => {
                self.scanning = true;
                self.emit_current().await;
                if let Err(err) = self.adapter.scan().await {
                    let msg = err.to_string();
                    let lower = msg.to_ascii_lowercase();
                    // CONTEXT: NetworkManager rate-limits back-to-back RequestScan calls; suppress expected cooldown errors.
                    if lower.contains("not allowed") || lower.contains("in progress") {
                        tracing::debug!(error = %msg, "ignoring rate-limited Wi-Fi scan request");
                    } else {
                        error = Some(msg);
                    }
                }
                self.scanning = false;
            }
            WifiCommand::SetEnabled(enabled) => {
                if let Err(err) = self.adapter.set_enabled(enabled).await {
                    error = Some(err.to_string());
                }
            }
            WifiCommand::Connect {
                ssid,
                interface,
                password,
            } => {
                if let Some(in_flight) = &self.connecting_ssid {
                    self.last_snapshot.error = Some(format!("Already connecting to {in_flight}"));
                    self.emit_current().await;
                    return;
                }
                self.connecting_ssid = Some(ssid.clone());
                self.last_snapshot.error = None;
                self.emit_current().await;
                let iface = if interface.is_empty() {
                    None
                } else {
                    Some(interface.as_str())
                };
                if let Err(err) = self
                    .adapter
                    .connect(&ssid, iface, password.as_deref())
                    .await
                {
                    error = Some(err.to_string());
                }
                self.connecting_ssid = None;
            }
            WifiCommand::Disconnect { interface } => {
                if let Err(err) = self.adapter.disconnect(interface.as_deref()).await {
                    error = Some(err.to_string());
                }
            }
            WifiCommand::Forget { ssid } => {
                if let Err(err) = self.adapter.forget(&ssid).await {
                    error = Some(err.to_string());
                }
            }
        }
        self.refresh(error).await;
    }

    async fn emit_current(&mut self) {
        self.last_snapshot.scanning = self.scanning;
        self.last_snapshot
            .connecting_ssid
            .clone_from(&self.connecting_ssid);
        let _ = self
            .event_tx
            .send(BackendEvent::WifiUpdated(Box::new(
                self.last_snapshot.clone(),
            )))
            .await;
    }
}

/// Runs the production `NetworkManager` Wi-Fi worker loop on the Tokio runtime.
pub async fn run_wifi_worker(
    mut cmd_rx: mpsc::UnboundedReceiver<WifiCommand>,
    event_tx: async_channel::Sender<BackendEvent>,
) {
    let adapter = match NmrsWifiAdapter::connect_system().await {
        Ok(adapter) => Arc::new(adapter),
        Err(err) => {
            let snap = WifiSnapshot {
                error: Some(err.to_string()),
                ..WifiSnapshot::default()
            };
            let _ = event_tx
                .send(BackendEvent::WifiUpdated(Box::new(snap.clone())))
                .await;
            while cmd_rx.recv().await.is_some() {
                if let Ok(reconnected) = NmrsWifiAdapter::connect_system().await {
                    return run_connected_wifi_loop(Arc::new(reconnected), cmd_rx, event_tx).await;
                }
                let _ = event_tx
                    .send(BackendEvent::WifiUpdated(Box::new(snap.clone())))
                    .await;
            }
            return;
        }
    };

    run_connected_wifi_loop(adapter, cmd_rx, event_tx).await;
}

async fn run_connected_wifi_loop(
    adapter: Arc<NmrsWifiAdapter>,
    mut cmd_rx: mpsc::UnboundedReceiver<WifiCommand>,
    event_tx: async_channel::Sender<BackendEvent>,
) {
    let mut service = WifiService::new(Arc::clone(&adapter), event_tx);
    service.refresh(None).await;
    if service.is_radio_enabled() {
        // CONTEXT: Trigger a best-effort initial scan so newly enabled hotspots appear immediately.
        let _ = adapter.scan().await;
    }

    let mut nm_stream = adapter.client().network_events().await.ok();
    let mut debounce_pending = false;
    let debounce_sleep = tokio::time::sleep(DEBOUNCE_DELAY);
    tokio::pin!(debounce_sleep);

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else {
                    break;
                };
                service.handle_command(cmd).await;
            }
            event = async {
                match nm_stream.as_mut() {
                    Some(stream) => stream.next().await,
                    None => std::future::pending().await,
                }
            } => {
                if event.is_some() {
                    debounce_pending = true;
                    debounce_sleep.as_mut().reset(tokio::time::Instant::now() + DEBOUNCE_DELAY);
                } else {
                    nm_stream = None;
                }
            }
            () = &mut debounce_sleep, if debounce_pending => {
                debounce_pending = false;
                service.refresh(None).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    mod wifi_service {
        use std::sync::{Arc, Mutex};

        use crate::backend::traits::{BackendError, WifiAdapter, WifiError};
        use crate::backend::wifi::{WifiCommand, WifiService};
        use crate::models::{
            BackendEvent, WifiNetworkItem, WifiRadioState, WifiSecurityKind, WifiSnapshot,
        };

        struct FakeWifiAdapter {
            calls: Mutex<Vec<String>>,
            connect_error: Option<String>,
            snapshot: Mutex<WifiSnapshot>,
        }

        impl FakeWifiAdapter {
            fn new(connect_error: Option<&str>) -> Self {
                Self {
                    calls: Mutex::new(Vec::new()),
                    connect_error: connect_error.map(str::to_owned),
                    snapshot: Mutex::new(WifiSnapshot {
                        radio: WifiRadioState {
                            enabled: true,
                            hardware_enabled: true,
                            present: true,
                        },
                        networks: vec![WifiNetworkItem {
                            ssid: "Studio".to_owned(),
                            interface: "wlan0".to_owned(),
                            strength: 82,
                            frequency_mhz: Some(5180),
                            security: WifiSecurityKind::Wpa2,
                            is_active: false,
                            is_known: false,
                        }],
                        scanning: false,
                        connecting_ssid: None,
                        error: None,
                    }),
                }
            }

            fn record(&self, entry: String) {
                if let Ok(mut guard) = self.calls.lock() {
                    guard.push(entry);
                }
            }

            fn recorded(&self) -> Vec<String> {
                self.calls
                    .lock()
                    .map_or_else(|_| Vec::new(), |guard| guard.clone())
            }
        }

        impl WifiAdapter for FakeWifiAdapter {
            fn snapshot(
                &self,
            ) -> impl std::future::Future<Output = Result<WifiSnapshot, BackendError>> + Send
            {
                let snap = self
                    .snapshot
                    .lock()
                    .map_or_else(|_| WifiSnapshot::default(), |g| g.clone());
                std::future::ready(Ok(snap))
            }

            fn set_enabled(
                &self,
                enabled: bool,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record(format!("set_enabled:{enabled}"));
                std::future::ready(Ok(()))
            }

            fn scan(&self) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record("scan".to_owned());
                std::future::ready(Ok(()))
            }

            fn connect(
                &self,
                ssid: &str,
                interface: Option<&str>,
                password: Option<&str>,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record(format!(
                    "connect:{ssid}:{}:{}",
                    interface.unwrap_or(""),
                    password.is_some()
                ));
                let res = match &self.connect_error {
                    Some(msg) => Err(WifiError::Operation(msg.clone()).into()),
                    None => Ok(()),
                };
                std::future::ready(res)
            }

            fn disconnect(
                &self,
                interface: Option<&str>,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record(format!("disconnect:{}", interface.unwrap_or("")));
                std::future::ready(Ok(()))
            }

            fn forget(
                &self,
                ssid: &str,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record(format!("forget:{ssid}"));
                std::future::ready(Ok(()))
            }
        }

        #[tokio::test]
        async fn connects_with_password_and_emits_updated_snapshot() {
            let adapter = Arc::new(FakeWifiAdapter::new(None));
            let (tx, rx) = async_channel::unbounded();
            let mut service = WifiService::new(Arc::clone(&adapter), tx);

            service
                .handle_command(WifiCommand::Connect {
                    ssid: "Studio".to_owned(),
                    interface: "wlan0".to_owned(),
                    password: Some("secret123".to_owned()),
                })
                .await;

            assert_eq!(adapter.recorded(), vec!["connect:Studio:wlan0:true"]);
            let mut last = None;
            while let Ok(evt) = rx.try_recv() {
                last = Some(evt);
            }
            assert!(
                matches!(last, Some(BackendEvent::WifiUpdated(ref s)) if s.error.is_none() && s.connecting_ssid.is_none())
            );
        }

        #[tokio::test]
        async fn propagates_connect_error_to_snapshot() {
            let adapter = Arc::new(FakeWifiAdapter::new(Some("bad passphrase")));
            let (tx, rx) = async_channel::unbounded();
            let mut service = WifiService::new(adapter, tx);

            service
                .handle_command(WifiCommand::Connect {
                    ssid: "Studio".to_owned(),
                    interface: "wlan0".to_owned(),
                    password: Some("wrong".to_owned()),
                })
                .await;

            let mut last_error = None;
            while let Ok(BackendEvent::WifiUpdated(snap)) = rx.try_recv() {
                last_error = snap.error;
            }
            assert_eq!(
                last_error.as_deref(),
                Some("Wi-Fi operation failed: bad passphrase")
            );
        }

        #[test]
        fn formats_wifi_error_display() {
            let err: BackendError = WifiError::Unavailable("no bus".to_owned()).into();
            assert_eq!(err.to_string(), "NetworkManager unavailable: no bus");
        }
    }
}
