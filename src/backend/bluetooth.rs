//! Bluetooth backend built on `bluer 0.17.4` with integrated `BlueZ` Pairing Agent.

use std::collections::HashMap;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bluer::agent::{
    Agent, AgentHandle, ReqError, ReqResult, RequestAuthorization, RequestConfirmation,
    RequestPasskey, RequestPinCode,
};
use bluer::{Adapter, Address, Session};
use futures::StreamExt;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::backend::traits::{BackendError, BluetoothAdapter, BluetoothError};
use crate::models::{
    BackendEvent, BluetoothAdapterState, BluetoothDeviceItem, BluetoothSnapshot, PairingDecision,
    PairingPromptKind, PairingRequest, sort_bluetooth_devices,
};

/// Automatic discovery stop timeout in seconds.
pub const SCAN_TIMEOUT_SECS: u64 = 20;

/// Debounce delay coalescing bursts of `BlueZ` property events.
const DEBOUNCE_DELAY: Duration = Duration::from_millis(150);

/// Internal command subset routed to [`BluetoothService`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BluetoothCommand {
    /// Power the adapter on or off.
    SetPowered(bool),
    /// Toggle discoverability.
    SetDiscoverable(bool),
    /// Start or stop device discovery.
    SetScanning(bool),
    /// Connect to a paired device.
    Connect(String),
    /// Disconnect a connected device.
    Disconnect(String),
    /// Pair, trust, and connect a discovered device.
    PairAndConnect(String),
    /// Remove (unpair) a device.
    Remove(String),
    /// Reply to a pending pairing agent prompt.
    PairingReply {
        /// Identifier matching [`PairingRequest::id`].
        id: u64,
        /// User decision.
        decision: PairingDecision,
    },
}

/// Shared registry storing pending `BlueZ` agent oneshot reply senders.
///
/// The mutex is only locked synchronously for insert/remove — never across `.await`.
#[derive(Clone, Default)]
pub struct PairingRegistry {
    next_id: Arc<AtomicU64>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<PairingDecision>>>>,
}

impl PairingRegistry {
    /// Allocates a request ID and registers a oneshot reply channel.
    #[must_use]
    pub fn register(&self) -> (u64, oneshot::Receiver<PairingDecision>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        if let Ok(mut guard) = self.pending.lock() {
            guard.insert(id, tx);
        }
        (id, rx)
    }

    /// Delivers a user decision to the pending request with `id`.
    pub fn reply(&self, id: u64, decision: PairingDecision) {
        let sender = self
            .pending
            .lock()
            .ok()
            .and_then(|mut guard| guard.remove(&id));
        if let Some(tx) = sender {
            let _ = tx.send(decision);
        }
    }

    /// Removes a pending entry if the `BlueZ` callback finishes or cancels.
    pub fn remove(&self, id: u64) {
        if let Ok(mut guard) = self.pending.lock() {
            guard.remove(&id);
        }
    }

    /// Rejects all pending requests (used during shutdown).
    pub fn cancel_all(&self) {
        let drained: Vec<oneshot::Sender<PairingDecision>> = self.pending.lock().map_or_else(
            |_| Vec::new(),
            |mut guard| guard.drain().map(|(_, tx)| tx).collect(),
        );
        for tx in drained {
            let _ = tx.send(PairingDecision::Reject);
        }
    }
}

/// Production [`BluetoothAdapter`] backed by `BlueZ` via `bluer`.
pub struct BluerBluetoothAdapter {
    _session: Session,
    adapter: Adapter,
    _agent_handle: Option<AgentHandle>,
    discovery_task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
}

impl BluerBluetoothAdapter {
    /// Connects to `BlueZ`, selects the default adapter, and registers the pairing agent.
    ///
    /// # Errors
    ///
    /// Returns [`BluetoothError::Unavailable`] if `BlueZ` is unreachable or no adapter exists.
    pub async fn connect_system(
        event_tx: async_channel::Sender<BackendEvent>,
        registry: PairingRegistry,
    ) -> Result<Self, BluetoothError> {
        let session = Session::new()
            .await
            .map_err(|err| BluetoothError::Unavailable(err.to_string()))?;
        let adapter = session
            .default_adapter()
            .await
            .map_err(|err| BluetoothError::Unavailable(err.to_string()))?;
        let agent_handle = register_pairing_agent(&session, &adapter, event_tx, registry).await;
        Ok(Self {
            _session: session,
            adapter,
            _agent_handle: agent_handle,
            discovery_task: tokio::sync::Mutex::new(None),
        })
    }

    /// Returns a reference to the underlying `bluer::Adapter`.
    #[must_use]
    pub fn adapter(&self) -> &Adapter {
        &self.adapter
    }
}

async fn device_display_name(adapter: &Adapter, address: Address) -> String {
    if let Ok(device) = adapter.device(address) {
        if let Ok(Some(name)) = device.name().await
            && !name.trim().is_empty()
        {
            return name;
        }
        if let Ok(alias) = device.alias().await
            && !alias.trim().is_empty()
        {
            return alias;
        }
    }
    address.to_string()
}

#[expect(
    clippy::too_many_lines,
    reason = "registers all six BlueZ Agent1 callbacks in one cohesive struct literal"
)]
fn build_agent(
    request_default: bool,
    adapter: &Adapter,
    event_tx: &async_channel::Sender<BackendEvent>,
    registry: &PairingRegistry,
) -> Agent {
    let adapter_confirm = adapter.clone();
    let tx_confirm = event_tx.clone();
    let reg_confirm = registry.clone();

    let adapter_auth = adapter.clone();
    let tx_auth = event_tx.clone();
    let reg_auth = registry.clone();

    let adapter_pin = adapter.clone();
    let tx_pin = event_tx.clone();
    let reg_pin = registry.clone();

    let adapter_pk = adapter.clone();
    let tx_pk = event_tx.clone();
    let reg_pk = registry.clone();

    let adapter_disp_pk = adapter.clone();
    let tx_disp_pk = event_tx.clone();

    let adapter_disp_pin = adapter.clone();
    let tx_disp_pin = event_tx.clone();

    Agent {
        request_default,
        request_confirmation: Some(Box::new(move |req: RequestConfirmation| {
            let adapter = adapter_confirm.clone();
            let tx = tx_confirm.clone();
            let reg = reg_confirm.clone();
            Box::pin(async move {
                let device_name = device_display_name(&adapter, req.device).await;
                let (id, rx) = reg.register();
                let _ = tx
                    .send(BackendEvent::BtPairingPrompt(Some(Box::new(
                        PairingRequest {
                            id,
                            device_name,
                            device_address: req.device.to_string(),
                            kind: PairingPromptKind::ConfirmPasskey {
                                passkey: req.passkey,
                            },
                        },
                    ))))
                    .await;
                let decision = rx.await.unwrap_or(PairingDecision::Reject);
                reg.remove(id);
                let _ = tx.send(BackendEvent::BtPairingPrompt(None)).await;
                match decision {
                    PairingDecision::Accept => Ok(()),
                    _ => Err(ReqError::Rejected),
                }
            })
        })),
        request_authorization: Some(Box::new(move |req: RequestAuthorization| {
            let adapter = adapter_auth.clone();
            let tx = tx_auth.clone();
            let reg = reg_auth.clone();
            Box::pin(async move {
                let device_name = device_display_name(&adapter, req.device).await;
                let (id, rx) = reg.register();
                let _ = tx
                    .send(BackendEvent::BtPairingPrompt(Some(Box::new(
                        PairingRequest {
                            id,
                            device_name,
                            device_address: req.device.to_string(),
                            kind: PairingPromptKind::Authorize,
                        },
                    ))))
                    .await;
                let decision = rx.await.unwrap_or(PairingDecision::Reject);
                reg.remove(id);
                let _ = tx.send(BackendEvent::BtPairingPrompt(None)).await;
                match decision {
                    PairingDecision::Accept => Ok(()),
                    _ => Err(ReqError::Rejected),
                }
            })
        })),
        request_pin_code: Some(Box::new(move |req: RequestPinCode| {
            let adapter = adapter_pin.clone();
            let tx = tx_pin.clone();
            let reg = reg_pin.clone();
            Box::pin(async move {
                let device_name = device_display_name(&adapter, req.device).await;
                let (id, rx) = reg.register();
                let _ = tx
                    .send(BackendEvent::BtPairingPrompt(Some(Box::new(
                        PairingRequest {
                            id,
                            device_name,
                            device_address: req.device.to_string(),
                            kind: PairingPromptKind::RequestPinCode,
                        },
                    ))))
                    .await;
                let decision = rx.await.unwrap_or(PairingDecision::Reject);
                reg.remove(id);
                let _ = tx.send(BackendEvent::BtPairingPrompt(None)).await;
                match decision {
                    PairingDecision::PinCode(pin) => Ok(pin),
                    _ => Err(ReqError::Rejected),
                }
            })
        })),
        request_passkey: Some(Box::new(move |req: RequestPasskey| {
            let adapter = adapter_pk.clone();
            let tx = tx_pk.clone();
            let reg = reg_pk.clone();
            Box::pin(async move {
                let device_name = device_display_name(&adapter, req.device).await;
                let (id, rx) = reg.register();
                let _ = tx
                    .send(BackendEvent::BtPairingPrompt(Some(Box::new(
                        PairingRequest {
                            id,
                            device_name,
                            device_address: req.device.to_string(),
                            kind: PairingPromptKind::RequestPasskey,
                        },
                    ))))
                    .await;
                let decision = rx.await.unwrap_or(PairingDecision::Reject);
                reg.remove(id);
                let _ = tx.send(BackendEvent::BtPairingPrompt(None)).await;
                match decision {
                    PairingDecision::Passkey(pk) => Ok(pk),
                    _ => Err(ReqError::Rejected),
                }
            })
        })),
        display_passkey: Some(Box::new(move |req| {
            let adapter = adapter_disp_pk.clone();
            let tx = tx_disp_pk.clone();
            Box::pin(async move {
                let device_name = device_display_name(&adapter, req.device).await;
                let _ = tx
                    .send(BackendEvent::BtPairingPrompt(Some(Box::new(
                        PairingRequest {
                            id: 0,
                            device_name,
                            device_address: req.device.to_string(),
                            kind: PairingPromptKind::DisplayPasskey {
                                passkey: req.passkey,
                                entered: req.entered,
                            },
                        },
                    ))))
                    .await;
                let cancel_tx = tx.clone();
                tokio::spawn(async move {
                    let _ = req.cancel.await;
                    let _ = cancel_tx.send(BackendEvent::BtPairingPrompt(None)).await;
                });
                ReqResult::Ok(())
            })
        })),
        display_pin_code: Some(Box::new(move |req| {
            let adapter = adapter_disp_pin.clone();
            let tx = tx_disp_pin.clone();
            Box::pin(async move {
                let device_name = device_display_name(&adapter, req.device).await;
                let _ = tx
                    .send(BackendEvent::BtPairingPrompt(Some(Box::new(
                        PairingRequest {
                            id: 0,
                            device_name,
                            device_address: req.device.to_string(),
                            kind: PairingPromptKind::DisplayPinCode {
                                pincode: req.pincode,
                            },
                        },
                    ))))
                    .await;
                let cancel_tx = tx.clone();
                tokio::spawn(async move {
                    let _ = req.cancel.await;
                    let _ = cancel_tx.send(BackendEvent::BtPairingPrompt(None)).await;
                });
                ReqResult::Ok(())
            })
        })),
        ..Default::default()
    }
}

async fn register_pairing_agent(
    session: &Session,
    adapter: &Adapter,
    event_tx: async_channel::Sender<BackendEvent>,
    registry: PairingRegistry,
) -> Option<AgentHandle> {
    let default_agent = build_agent(true, adapter, &event_tx, &registry);
    match session.register_agent(default_agent).await {
        Ok(handle) => Some(handle),
        Err(err) => {
            // CONTEXT: Another desktop agent may hold default; retry non-default registration.
            tracing::warn!(error = %err, "default BlueZ agent registration failed; retrying non-default");
            let fallback_agent = build_agent(false, adapter, &event_tx, &registry);
            match session.register_agent(fallback_agent).await {
                Ok(handle) => Some(handle),
                Err(fallback_err) => {
                    tracing::warn!(error = %fallback_err, "BlueZ agent registration failed");
                    None
                }
            }
        }
    }
}

fn parse_address(address: &str) -> Result<Address, BackendError> {
    Address::from_str(address)
        .map_err(|_| BluetoothError::InvalidAddress(address.to_owned()).into())
}

impl BluetoothAdapter for BluerBluetoothAdapter {
    async fn snapshot(&self) -> Result<BluetoothSnapshot, BackendError> {
        let alias = self.adapter.alias().await.unwrap_or_default();
        let address = self
            .adapter
            .address()
            .await
            .map_or_else(|_| String::new(), |a| a.to_string());
        let powered = self.adapter.is_powered().await.unwrap_or(false);
        let discoverable = self.adapter.is_discoverable().await.unwrap_or(false);
        let discovering = self.adapter.is_discovering().await.unwrap_or(false);

        let mut devices = Vec::new();
        if let Ok(addresses) = self.adapter.device_addresses().await {
            for addr in addresses {
                let Ok(device) = self.adapter.device(addr) else {
                    continue;
                };
                // CONTEXT: Transient BLE devices can disappear mid-enumeration.
                let Ok(dev_alias) = device.alias().await else {
                    continue;
                };
                let name = device.name().await.ok().flatten();
                let icon = device.icon().await.ok().flatten();
                let connected = device.is_connected().await.unwrap_or(false);
                let paired = device.is_paired().await.unwrap_or(false);
                let trusted = device.is_trusted().await.unwrap_or(false);
                let battery_percent = device.battery_percentage().await.ok().flatten();
                devices.push(BluetoothDeviceItem {
                    address: addr.to_string(),
                    alias: dev_alias,
                    name,
                    icon,
                    connected,
                    paired,
                    trusted,
                    battery_percent,
                });
            }
        }
        sort_bluetooth_devices(&mut devices);

        Ok(BluetoothSnapshot {
            adapter: BluetoothAdapterState {
                present: true,
                alias,
                address,
                powered,
                discoverable,
                discovering,
                scan_remaining_secs: None,
            },
            devices,
            busy_address: None,
            error: None,
        })
    }

    async fn set_powered(&self, powered: bool) -> Result<(), BackendError> {
        self.adapter
            .set_powered(powered)
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()).into())
    }

    async fn set_discoverable(&self, discoverable: bool) -> Result<(), BackendError> {
        self.adapter
            .set_discoverable(discoverable)
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()).into())
    }

    async fn start_discovery(&self) -> Result<(), BackendError> {
        let mut slot = self.discovery_task.lock().await;
        if let Some(handle) = slot.take() {
            handle.abort();
        }
        let mut stream = self
            .adapter
            .discover_devices()
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()))?;
        let task = tokio::spawn(async move { while stream.next().await.is_some() {} });
        *slot = Some(task);
        Ok(())
    }

    async fn stop_discovery(&self) -> Result<(), BackendError> {
        let mut slot = self.discovery_task.lock().await;
        if let Some(handle) = slot.take() {
            handle.abort();
        }
        Ok(())
    }

    async fn connect(&self, address: &str) -> Result<(), BackendError> {
        let addr = parse_address(address)?;
        let device = self
            .adapter
            .device(addr)
            .map_err(|err| BluetoothError::Operation(err.to_string()))?;
        device
            .connect()
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()).into())
    }

    async fn disconnect(&self, address: &str) -> Result<(), BackendError> {
        let addr = parse_address(address)?;
        let device = self
            .adapter
            .device(addr)
            .map_err(|err| BluetoothError::Operation(err.to_string()))?;
        device
            .disconnect()
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()).into())
    }

    async fn pair_and_connect(&self, address: &str) -> Result<(), BackendError> {
        let addr = parse_address(address)?;
        let device = self
            .adapter
            .device(addr)
            .map_err(|err| BluetoothError::Operation(err.to_string()))?;
        if !device.is_paired().await.unwrap_or(false) {
            device
                .pair()
                .await
                .map_err(|err| BluetoothError::Operation(err.to_string()))?;
        }
        let _ = device.set_trusted(true).await;
        device
            .connect()
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()).into())
    }

    async fn remove(&self, address: &str) -> Result<(), BackendError> {
        let addr = parse_address(address)?;
        self.adapter
            .remove_device(addr)
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()).into())
    }
}

/// Orchestrator managing Bluetooth commands, 20s discovery auto-stop, and pairing replies.
pub struct BluetoothService<T: BluetoothAdapter> {
    adapter: Arc<T>,
    event_tx: async_channel::Sender<BackendEvent>,
    registry: PairingRegistry,
    scan_deadline: Option<Instant>,
    busy_address: Option<String>,
    last_snapshot: BluetoothSnapshot,
}

impl<T: BluetoothAdapter> BluetoothService<T> {
    /// Creates a new [`BluetoothService`].
    #[must_use]
    pub fn new(
        adapter: Arc<T>,
        event_tx: async_channel::Sender<BackendEvent>,
        registry: PairingRegistry,
    ) -> Self {
        Self {
            adapter,
            event_tx,
            registry,
            scan_deadline: None,
            busy_address: None,
            last_snapshot: BluetoothSnapshot::default(),
        }
    }

    /// Returns the remaining discovery seconds if a timed scan is active.
    #[must_use]
    pub fn scan_remaining_secs(&self) -> Option<u8> {
        let deadline = self.scan_deadline?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Some(0);
        }
        let secs = remaining
            .as_secs()
            .saturating_add(u64::from(remaining.subsec_nanos() > 0));
        u8::try_from(secs.min(SCAN_TIMEOUT_SECS)).ok()
    }

    /// Returns whether a timed discovery scan is currently running.
    #[must_use]
    pub fn is_scanning(&self) -> bool {
        self.scan_deadline.is_some()
    }

    /// Refreshes adapter/device state and pushes [`BackendEvent::BtUpdated`].
    pub async fn refresh(&mut self, error_override: Option<String>) {
        match self.adapter.snapshot().await {
            Ok(mut snap) => {
                if let Some(remaining) = self.scan_remaining_secs() {
                    snap.adapter.discovering = true;
                    snap.adapter.scan_remaining_secs = Some(remaining);
                }
                snap.busy_address.clone_from(&self.busy_address);
                snap.error = error_override;
                self.last_snapshot = snap.clone();
                let _ = self
                    .event_tx
                    .send(BackendEvent::BtUpdated(Box::new(snap)))
                    .await;
            }
            Err(err) => {
                self.last_snapshot
                    .busy_address
                    .clone_from(&self.busy_address);
                self.last_snapshot.error = Some(error_override.unwrap_or_else(|| err.to_string()));
                let _ = self
                    .event_tx
                    .send(BackendEvent::BtUpdated(Box::new(
                        self.last_snapshot.clone(),
                    )))
                    .await;
            }
        }
    }

    /// Stops discovery cleanly if active (used on timeout or app shutdown).
    pub async fn stop_scanning(&mut self) {
        if self.scan_deadline.take().is_some() {
            let _ = self.adapter.stop_discovery().await;
        }
    }

    /// Checks whether the 20s discovery deadline has elapsed and updates countdown.
    pub async fn tick_scan_timer(&mut self) {
        if let Some(deadline) = self.scan_deadline {
            if Instant::now() >= deadline {
                self.stop_scanning().await;
            }
            self.refresh(None).await;
        }
    }

    #[cfg(test)]
    fn expire_scan_deadline_now(&mut self) {
        self.scan_deadline = Some(Instant::now());
    }

    /// Handles a single [`BluetoothCommand`].
    pub async fn handle_command(&mut self, cmd: BluetoothCommand) {
        let mut error = None;
        match cmd {
            BluetoothCommand::SetPowered(powered) => {
                if !powered {
                    self.stop_scanning().await;
                }
                if let Err(err) = self.adapter.set_powered(powered).await {
                    error = Some(err.to_string());
                }
            }
            BluetoothCommand::SetDiscoverable(discoverable) => {
                if let Err(err) = self.adapter.set_discoverable(discoverable).await {
                    error = Some(err.to_string());
                }
            }
            BluetoothCommand::SetScanning(true) => match self.adapter.start_discovery().await {
                Ok(()) => {
                    self.scan_deadline =
                        Some(Instant::now() + Duration::from_secs(SCAN_TIMEOUT_SECS));
                }
                Err(err) => error = Some(err.to_string()),
            },
            BluetoothCommand::SetScanning(false) => {
                self.scan_deadline = None;
                if let Err(err) = self.adapter.stop_discovery().await {
                    error = Some(err.to_string());
                }
            }
            BluetoothCommand::Connect(addr) => {
                error = self.run_device_op(addr, DeviceOp::Connect).await;
            }
            BluetoothCommand::Disconnect(addr) => {
                error = self.run_device_op(addr, DeviceOp::Disconnect).await;
            }
            BluetoothCommand::PairAndConnect(addr) => {
                error = self.run_device_op(addr, DeviceOp::PairAndConnect).await;
            }
            BluetoothCommand::Remove(addr) => {
                error = self.run_device_op(addr, DeviceOp::Remove).await;
            }
            BluetoothCommand::PairingReply { id, decision } => {
                self.registry.reply(id, decision);
                return;
            }
        }
        self.refresh(error).await;
    }

    async fn run_device_op(&mut self, addr: String, op: DeviceOp) -> Option<String> {
        self.busy_address = Some(addr.clone());
        self.last_snapshot.busy_address = Some(addr.clone());
        let _ = self
            .event_tx
            .send(BackendEvent::BtUpdated(Box::new(
                self.last_snapshot.clone(),
            )))
            .await;

        let result = match op {
            DeviceOp::Connect => self.adapter.connect(&addr).await,
            DeviceOp::Disconnect => self.adapter.disconnect(&addr).await,
            DeviceOp::PairAndConnect => self.adapter.pair_and_connect(&addr).await,
            DeviceOp::Remove => self.adapter.remove(&addr).await,
        };
        self.busy_address = None;
        result.err().map(|err| err.to_string())
    }
}

#[derive(Copy, Clone)]
enum DeviceOp {
    Connect,
    Disconnect,
    PairAndConnect,
    Remove,
}

/// Runs the production `BlueZ` Bluetooth worker loop on the Tokio runtime.
pub async fn run_bluetooth_worker(
    mut cmd_rx: mpsc::UnboundedReceiver<BluetoothCommand>,
    event_tx: async_channel::Sender<BackendEvent>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let registry = PairingRegistry::default();
    let adapter =
        match BluerBluetoothAdapter::connect_system(event_tx.clone(), registry.clone()).await {
            Ok(adapter) => Arc::new(adapter),
            Err(err) => {
                let snap = BluetoothSnapshot {
                    error: Some(err.to_string()),
                    ..BluetoothSnapshot::default()
                };
                let _ = event_tx
                    .send(BackendEvent::BtUpdated(Box::new(snap.clone())))
                    .await;
                loop {
                    tokio::select! {
                        cmd = cmd_rx.recv() => {
                            let Some(cmd) = cmd else { break };
                            if let BluetoothCommand::PairingReply { id, decision } = cmd {
                                registry.reply(id, decision);
                                continue;
                            }
                            if let Ok(reconnected) = BluerBluetoothAdapter::connect_system(
                                event_tx.clone(),
                                registry.clone(),
                            ).await {
                                run_connected_bt_loop(
                                    Arc::new(reconnected),
                                    registry,
                                    cmd_rx,
                                    event_tx,
                                    shutdown_rx,
                                )
                                .await;
                                return;
                            }
                            let _ = event_tx
                                .send(BackendEvent::BtUpdated(Box::new(snap.clone())))
                                .await;
                        }
                        _ = shutdown_rx.changed() => break,
                    }
                }
                return;
            }
        };

    run_connected_bt_loop(adapter, registry, cmd_rx, event_tx, shutdown_rx).await;
}

async fn run_connected_bt_loop(
    adapter: Arc<BluerBluetoothAdapter>,
    registry: PairingRegistry,
    mut cmd_rx: mpsc::UnboundedReceiver<BluetoothCommand>,
    event_tx: async_channel::Sender<BackendEvent>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut service = BluetoothService::new(Arc::clone(&adapter), event_tx, registry.clone());
    service.refresh(None).await;

    let mut bt_events = adapter.adapter().events().await.ok();
    let mut scan_tick = tokio::time::interval(Duration::from_secs(1));
    scan_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let mut debounce_pending = false;
    let debounce_sleep = tokio::time::sleep(DEBOUNCE_DELAY);
    tokio::pin!(debounce_sleep);

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { break };
                service.handle_command(cmd).await;
            }
            event = async {
                match bt_events.as_mut() {
                    Some(stream) => stream.next().await,
                    None => std::future::pending().await,
                }
            } => {
                if event.is_some() {
                    debounce_pending = true;
                    debounce_sleep.as_mut().reset(Instant::now() + DEBOUNCE_DELAY);
                } else {
                    bt_events = None;
                }
            }
            () = &mut debounce_sleep, if debounce_pending => {
                debounce_pending = false;
                service.refresh(None).await;
            }
            _ = scan_tick.tick(), if service.is_scanning() => {
                service.tick_scan_timer().await;
            }
            _ = shutdown_rx.changed() => break,
        }
    }

    registry.cancel_all();
    service.stop_scanning().await;
}

#[cfg(test)]
mod tests {
    mod bluetooth_service {
        use std::sync::{Arc, Mutex};

        use crate::backend::bluetooth::{BluetoothCommand, BluetoothService, PairingRegistry};
        use crate::backend::traits::{BackendError, BluetoothAdapter, BluetoothError};
        use crate::models::{
            BackendEvent, BluetoothAdapterState, BluetoothSnapshot, PairingDecision,
        };

        struct FakeBluetoothAdapter {
            calls: Mutex<Vec<String>>,
        }

        impl FakeBluetoothAdapter {
            fn new() -> Self {
                Self {
                    calls: Mutex::new(Vec::new()),
                }
            }

            fn record(&self, call: String) {
                if let Ok(mut guard) = self.calls.lock() {
                    guard.push(call);
                }
            }

            fn recorded(&self) -> Vec<String> {
                self.calls.lock().map_or_else(|_| Vec::new(), |g| g.clone())
            }
        }

        impl BluetoothAdapter for FakeBluetoothAdapter {
            fn snapshot(
                &self,
            ) -> impl std::future::Future<Output = Result<BluetoothSnapshot, BackendError>> + Send
            {
                std::future::ready(Ok(BluetoothSnapshot {
                    adapter: BluetoothAdapterState {
                        present: true,
                        alias: "host".to_owned(),
                        address: "00:11:22:33:44:55".to_owned(),
                        powered: true,
                        discoverable: false,
                        discovering: false,
                        scan_remaining_secs: None,
                    },
                    devices: Vec::new(),
                    busy_address: None,
                    error: None,
                }))
            }

            fn set_powered(
                &self,
                powered: bool,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record(format!("powered:{powered}"));
                std::future::ready(Ok(()))
            }

            fn set_discoverable(
                &self,
                discoverable: bool,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record(format!("discoverable:{discoverable}"));
                std::future::ready(Ok(()))
            }

            fn start_discovery(
                &self,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record("start_discovery".to_owned());
                std::future::ready(Ok(()))
            }

            fn stop_discovery(
                &self,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record("stop_discovery".to_owned());
                std::future::ready(Ok(()))
            }

            fn connect(
                &self,
                address: &str,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record(format!("connect:{address}"));
                std::future::ready(Ok(()))
            }

            fn disconnect(
                &self,
                address: &str,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record(format!("disconnect:{address}"));
                std::future::ready(Ok(()))
            }

            fn pair_and_connect(
                &self,
                address: &str,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record(format!("pair_and_connect:{address}"));
                std::future::ready(Ok(()))
            }

            fn remove(
                &self,
                address: &str,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                self.record(format!("remove:{address}"));
                std::future::ready(Ok(()))
            }
        }

        #[tokio::test]
        async fn auto_stops_discovery_when_deadline_expires() {
            let adapter = Arc::new(FakeBluetoothAdapter::new());
            let (tx, rx) = async_channel::unbounded();
            let mut service =
                BluetoothService::new(Arc::clone(&adapter), tx, PairingRegistry::default());

            service
                .handle_command(BluetoothCommand::SetScanning(true))
                .await;
            assert!(service.is_scanning());

            service.expire_scan_deadline_now();
            service.tick_scan_timer().await;

            assert!(!service.is_scanning());
            assert_eq!(
                adapter.recorded(),
                vec!["start_discovery", "stop_discovery"]
            );
            assert!(rx.try_recv().is_ok());
        }

        #[tokio::test]
        async fn routes_pairing_reply_to_registered_sender() {
            let registry = PairingRegistry::default();
            let (id, rx) = registry.register();
            let adapter = Arc::new(FakeBluetoothAdapter::new());
            let (event_tx, _event_rx) = async_channel::unbounded();
            let mut service = BluetoothService::new(adapter, event_tx, registry);

            service
                .handle_command(BluetoothCommand::PairingReply {
                    id,
                    decision: PairingDecision::Accept,
                })
                .await;

            assert_eq!(rx.await.ok(), Some(PairingDecision::Accept));
        }

        #[tokio::test]
        async fn emits_pair_and_connect_then_remove() {
            let adapter = Arc::new(FakeBluetoothAdapter::new());
            let (tx, _rx) = async_channel::unbounded();
            let mut service =
                BluetoothService::new(Arc::clone(&adapter), tx, PairingRegistry::default());

            service
                .handle_command(BluetoothCommand::PairAndConnect(
                    "AA:BB:CC:DD:EE:FF".to_owned(),
                ))
                .await;
            service
                .handle_command(BluetoothCommand::Remove("AA:BB:CC:DD:EE:FF".to_owned()))
                .await;

            let _ = BackendEvent::BtPairingPrompt(None);
            assert_eq!(
                adapter.recorded(),
                vec![
                    "pair_and_connect:AA:BB:CC:DD:EE:FF",
                    "remove:AA:BB:CC:DD:EE:FF"
                ]
            );
        }

        #[test]
        fn formats_bluetooth_error_display() {
            let err: BackendError = BluetoothError::InvalidAddress("bad".to_owned()).into();
            assert_eq!(err.to_string(), "invalid Bluetooth address `bad`");
        }
    }
}
