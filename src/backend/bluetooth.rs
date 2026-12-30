//! Bluetooth backend built directly on `BlueZ` System D-Bus via `zbus 5`
//! with an integrated `org.bluez.Agent1` pairing agent.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{Stream, StreamExt};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use zbus::fdo::{ManagedObjects, ObjectManagerProxy};
use zbus::message::Type as MessageType;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue};
use zbus::{Connection, MatchRule, MessageStream, Proxy};

use crate::backend::traits::{
    BackendError, BluetoothAdapter, BluetoothAudioProfileProvider, BluetoothError,
};
use crate::models::{
    BackendEvent, BluetoothAdapterState, BluetoothAudioState, BluetoothDeviceItem,
    BluetoothSnapshot, PairingDecision, PairingPromptKind, PairingRequest,
    parse_wpctl_bluetooth_devices, parse_wpctl_profiles, sort_bluetooth_audio_profiles,
    sort_bluetooth_devices,
};

/// Automatic discovery stop timeout in seconds.
pub const SCAN_TIMEOUT_SECS: u64 = 20;

/// Debounce delay coalescing bursts of `BlueZ` property events.
const DEBOUNCE_DELAY: Duration = Duration::from_millis(150);

const BLUEZ_SERVICE: &str = "org.bluez";
const BLUEZ_ROOT_PATH: &str = "/";
const BLUEZ_AGENT_MANAGER_PATH: &str = "/org/bluez";
const DEFAULT_ADAPTER_PATH: &str = "/org/bluez/hci0";

const IFACE_ADAPTER: &str = "org.bluez.Adapter1";
const IFACE_DEVICE: &str = "org.bluez.Device1";
const IFACE_BATTERY: &str = "org.bluez.Battery1";
const IFACE_AGENT_MANAGER: &str = "org.bluez.AgentManager1";
const IFACE_PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const IFACE_OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

static NEXT_AGENT_SEQ: AtomicU64 = AtomicU64::new(1);

/// Delay after `wpctl set-profile` so PipeWire/WirePlumber finishes activating
/// the new profile before we re-query it.
const AUDIO_PROFILE_SETTLE_DELAY: Duration = Duration::from_millis(120);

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
    /// Refresh Bluetooth devices and audio profiles immediately.
    Refresh,
    /// Switch the `WirePlumber` audio profile for a connected Bluetooth device.
    SetAudioProfile {
        /// Device MAC address.
        address: String,
        /// `WirePlumber` profile index passed to `wpctl set-profile`.
        profile_index: u32,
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

// ---------------------------------------------------------------------------
// Pure D-Bus path / address / snapshot parsing helpers
// ---------------------------------------------------------------------------

fn normalize_mac_address(address: &str) -> Result<String, BluetoothError> {
    let trimmed = address.trim();
    let mut parts = trimmed.split(':');
    let mut normalized = String::with_capacity(17);
    let mut count = 0usize;

    for part in parts.by_ref() {
        if part.len() != 2 || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(BluetoothError::InvalidAddress(address.to_owned()));
        }
        if count > 0 {
            normalized.push(':');
        }
        normalized.push_str(&part.to_ascii_uppercase());
        count += 1;
    }

    if count != 6 {
        return Err(BluetoothError::InvalidAddress(address.to_owned()));
    }
    Ok(normalized)
}

fn device_object_path(
    adapter_path: &str,
    address: &str,
) -> Result<OwnedObjectPath, BluetoothError> {
    let normalized = normalize_mac_address(address)?;
    let path_str = format!("{adapter_path}/dev_{}", normalized.replace(':', "_"));
    OwnedObjectPath::try_from(path_str)
        .map_err(|_| BluetoothError::InvalidAddress(address.to_owned()))
}

fn mac_from_device_path(path: &str) -> Option<String> {
    let segment = path.rsplit('/').next()?;
    let raw = segment.strip_prefix("dev_")?;
    let candidate = raw.replace('_', ":");
    normalize_mac_address(&candidate).ok()
}

fn select_default_adapter_path(objects: &ManagedObjects) -> Option<OwnedObjectPath> {
    let mut candidates: Vec<&OwnedObjectPath> = objects
        .iter()
        .filter(|(path, ifaces)| {
            ifaces.contains_key(IFACE_ADAPTER) && path.as_str().starts_with("/org/bluez/")
        })
        .map(|(path, _)| path)
        .collect();
    if let Some(hci0) = candidates
        .iter()
        .find(|p| p.as_str() == DEFAULT_ADAPTER_PATH)
    {
        return Some((*hci0).clone());
    }
    candidates.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    candidates.into_iter().next().cloned()
}

fn prop_string(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let val = props.get(key)?;
    <&str>::try_from(val).ok().map(str::to_owned)
}

fn prop_bool(props: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    let val = props.get(key)?;
    bool::try_from(val).ok()
}

fn prop_u8(props: &HashMap<String, OwnedValue>, key: &str) -> Option<u8> {
    let val = props.get(key)?;
    u8::try_from(val).ok()
}

fn parse_snapshot_from_managed_objects(
    objects: &ManagedObjects,
    adapter_path: &OwnedObjectPath,
) -> Result<BluetoothSnapshot, BluetoothError> {
    let adapter_props = objects
        .get(adapter_path)
        .and_then(|ifaces| ifaces.get(IFACE_ADAPTER))
        .ok_or_else(|| BluetoothError::Unavailable("Bluetooth adapter disappeared".to_owned()))?;

    let alias = prop_string(adapter_props, "Alias").unwrap_or_default();
    let address = prop_string(adapter_props, "Address").unwrap_or_default();
    let powered = prop_bool(adapter_props, "Powered").unwrap_or(false);
    let discoverable = prop_bool(adapter_props, "Discoverable").unwrap_or(false);
    let discovering = prop_bool(adapter_props, "Discovering").unwrap_or(false);

    let prefix = format!("{}/", adapter_path.as_str());
    let mut devices = Vec::new();
    for (path, ifaces) in objects {
        let Some(rest) = path.as_str().strip_prefix(&prefix) else {
            continue;
        };
        if rest.contains('/') {
            continue;
        }
        let Some(dev_props) = ifaces.get(IFACE_DEVICE) else {
            continue;
        };
        let Some(dev_alias) = prop_string(dev_props, "Alias") else {
            continue;
        };
        let Some(dev_addr) =
            prop_string(dev_props, "Address").or_else(|| mac_from_device_path(path.as_str()))
        else {
            continue;
        };
        let name = prop_string(dev_props, "Name");
        let icon = prop_string(dev_props, "Icon");
        let connected = prop_bool(dev_props, "Connected").unwrap_or(false);
        let paired = prop_bool(dev_props, "Paired").unwrap_or(false);
        let trusted = prop_bool(dev_props, "Trusted").unwrap_or(false);
        let battery_percent = ifaces
            .get(IFACE_BATTERY)
            .and_then(|bat_props| prop_u8(bat_props, "Percentage"));

        devices.push(BluetoothDeviceItem {
            address: dev_addr,
            alias: dev_alias,
            name,
            icon,
            connected,
            paired,
            trusted,
            battery_percent,
            audio: None,
        });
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

fn is_zbus_error_name(err: &zbus::Error, expected: &str) -> bool {
    matches!(err, zbus::Error::MethodError(name, _, _) if name.as_str() == expected)
}

// ---------------------------------------------------------------------------
// BlueZ Pairing Agent (`org.bluez.Agent1`)
// ---------------------------------------------------------------------------

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
    Canceled(String),
}

struct BluezPairingAgent {
    conn: Connection,
    event_tx: async_channel::Sender<BackendEvent>,
    registry: PairingRegistry,
    cancel: tokio::sync::Mutex<Option<oneshot::Sender<()>>>,
}

impl BluezPairingAgent {
    fn new(
        conn: Connection,
        event_tx: async_channel::Sender<BackendEvent>,
        registry: PairingRegistry,
    ) -> Self {
        Self {
            conn,
            event_tx,
            registry,
            cancel: tokio::sync::Mutex::new(None),
        }
    }

    async fn arm_cancel(&self) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        *self.cancel.lock().await = Some(tx);
        rx
    }

    async fn trigger_cancel(&self) {
        if let Some(tx) = self.cancel.lock().await.take() {
            let _ = tx.send(());
        }
    }

    async fn resolve_device_identity(&self, device: &ObjectPath<'_>) -> (String, String) {
        let fallback_addr = mac_from_device_path(device.as_str()).unwrap_or_default();
        let Ok(proxy) = Proxy::new(&self.conn, BLUEZ_SERVICE, device.as_str(), IFACE_DEVICE).await
        else {
            return (fallback_addr.clone(), fallback_addr);
        };
        let address = proxy
            .get_property::<String>("Address")
            .await
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(fallback_addr);
        if let Ok(name) = proxy.get_property::<String>("Name").await
            && !name.trim().is_empty()
        {
            return (name, address);
        }
        if let Ok(alias) = proxy.get_property::<String>("Alias").await
            && !alias.trim().is_empty()
        {
            return (alias, address);
        }
        (address.clone(), address)
    }

    async fn run_interactive_prompt(
        &self,
        device: &ObjectPath<'_>,
        kind: PairingPromptKind,
    ) -> Result<PairingDecision, AgentError> {
        let cancel_rx = self.arm_cancel().await;
        let (device_name, device_address) = self.resolve_device_identity(device).await;
        let (id, reply_rx) = self.registry.register();
        let _ = self
            .event_tx
            .send(BackendEvent::BtPairingPrompt(Some(Box::new(
                PairingRequest {
                    id,
                    device_name,
                    device_address,
                    kind,
                },
            ))))
            .await;

        let result = tokio::select! {
            reply = reply_rx => Ok(reply.unwrap_or(PairingDecision::Reject)),
            _ = cancel_rx => Err(AgentError::Canceled("request canceled".to_owned())),
        };
        self.registry.remove(id);
        let _ = self
            .event_tx
            .send(BackendEvent::BtPairingPrompt(None))
            .await;
        result
    }
}

#[allow(clippy::unwrap_used)]
#[zbus::interface(name = "org.bluez.Agent1")]
impl BluezPairingAgent {
    async fn release(&self) {
        self.trigger_cancel().await;
    }

    async fn cancel(&self) {
        self.trigger_cancel().await;
    }

    async fn request_pin_code(&self, device: ObjectPath<'_>) -> Result<String, AgentError> {
        match self
            .run_interactive_prompt(&device, PairingPromptKind::RequestPinCode)
            .await?
        {
            PairingDecision::PinCode(pin) => Ok(pin),
            _ => Err(AgentError::Rejected("pairing rejected".to_owned())),
        }
    }

    async fn display_pin_code(
        &self,
        device: ObjectPath<'_>,
        pincode: String,
    ) -> Result<(), AgentError> {
        let cancel_rx = self.arm_cancel().await;
        let (device_name, device_address) = self.resolve_device_identity(&device).await;
        let _ = self
            .event_tx
            .send(BackendEvent::BtPairingPrompt(Some(Box::new(
                PairingRequest {
                    id: 0,
                    device_name,
                    device_address,
                    kind: PairingPromptKind::DisplayPinCode { pincode },
                },
            ))))
            .await;
        let cancel_tx = self.event_tx.clone();
        tokio::spawn(async move {
            // Only clear the prompt on an explicit Cancel/Release, not when superseded.
            if cancel_rx.await.is_ok() {
                let _ = cancel_tx.send(BackendEvent::BtPairingPrompt(None)).await;
            }
        });
        Ok(())
    }

    async fn request_passkey(&self, device: ObjectPath<'_>) -> Result<u32, AgentError> {
        match self
            .run_interactive_prompt(&device, PairingPromptKind::RequestPasskey)
            .await?
        {
            PairingDecision::Passkey(pk) => Ok(pk),
            _ => Err(AgentError::Rejected("pairing rejected".to_owned())),
        }
    }

    async fn display_passkey(
        &self,
        device: ObjectPath<'_>,
        passkey: u32,
        entered: u16,
    ) -> Result<(), AgentError> {
        let cancel_rx = self.arm_cancel().await;
        let (device_name, device_address) = self.resolve_device_identity(&device).await;
        let _ = self
            .event_tx
            .send(BackendEvent::BtPairingPrompt(Some(Box::new(
                PairingRequest {
                    id: 0,
                    device_name,
                    device_address,
                    kind: PairingPromptKind::DisplayPasskey { passkey, entered },
                },
            ))))
            .await;
        let cancel_tx = self.event_tx.clone();
        tokio::spawn(async move {
            // BlueZ sends repeated DisplayPasskey updates as digits are entered;
            // only clear the modal when BlueZ calls Cancel or Release.
            if cancel_rx.await.is_ok() {
                let _ = cancel_tx.send(BackendEvent::BtPairingPrompt(None)).await;
            }
        });
        Ok(())
    }

    async fn request_confirmation(
        &self,
        device: ObjectPath<'_>,
        passkey: u32,
    ) -> Result<(), AgentError> {
        match self
            .run_interactive_prompt(&device, PairingPromptKind::ConfirmPasskey { passkey })
            .await?
        {
            PairingDecision::Accept => Ok(()),
            _ => Err(AgentError::Rejected("pairing rejected".to_owned())),
        }
    }

    async fn request_authorization(&self, device: ObjectPath<'_>) -> Result<(), AgentError> {
        match self
            .run_interactive_prompt(&device, PairingPromptKind::Authorize)
            .await?
        {
            PairingDecision::Accept => Ok(()),
            _ => Err(AgentError::Rejected("pairing rejected".to_owned())),
        }
    }

    #[allow(clippy::unused_self)]
    fn authorize_service(&self, device: ObjectPath<'_>, uuid: String) -> Result<(), AgentError> {
        let _ = (device, uuid);
        Err(AgentError::Rejected(
            "service authorization not supported".to_owned(),
        ))
    }
}

struct AgentRegistration {
    conn: Connection,
    path: OwnedObjectPath,
}

impl Drop for AgentRegistration {
    fn drop(&mut self) {
        let conn = self.conn.clone();
        let path = self.path.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                if let Ok(proxy) = Proxy::new(
                    &conn,
                    BLUEZ_SERVICE,
                    BLUEZ_AGENT_MANAGER_PATH,
                    IFACE_AGENT_MANAGER,
                )
                .await
                {
                    let _: Result<(), zbus::Error> =
                        proxy.call("UnregisterAgent", &(path.as_ref(),)).await;
                }
                let _ = conn
                    .object_server()
                    .remove::<BluezPairingAgent, _>(&path)
                    .await;
            });
        }
    }
}

async fn register_pairing_agent(
    conn: &Connection,
    event_tx: async_channel::Sender<BackendEvent>,
    registry: PairingRegistry,
) -> Option<AgentRegistration> {
    let seq = NEXT_AGENT_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = OwnedObjectPath::try_from(format!(
        "/org/hyprcontrol/agent/{}_{}",
        std::process::id(),
        seq
    ))
    .ok()?;

    let agent = BluezPairingAgent::new(conn.clone(), event_tx, registry);
    if let Err(err) = conn.object_server().at(&path, agent).await {
        tracing::warn!(error = %err, "failed to export BlueZ pairing agent");
        return None;
    }

    let manager = match Proxy::new(
        conn,
        BLUEZ_SERVICE,
        BLUEZ_AGENT_MANAGER_PATH,
        IFACE_AGENT_MANAGER,
    )
    .await
    {
        Ok(proxy) => proxy,
        Err(err) => {
            tracing::warn!(error = %err, "failed to create BlueZ AgentManager1 proxy");
            let _ = conn
                .object_server()
                .remove::<BluezPairingAgent, _>(&path)
                .await;
            return None;
        }
    };

    if let Err(err) = manager
        .call::<_, _, ()>("RegisterAgent", &(path.as_ref(), "KeyboardDisplay"))
        .await
    {
        tracing::warn!(error = %err, "BlueZ agent registration failed");
        let _ = conn
            .object_server()
            .remove::<BluezPairingAgent, _>(&path)
            .await;
        return None;
    }

    if let Err(err) = manager
        .call::<_, _, ()>("RequestDefaultAgent", &(path.as_ref(),))
        .await
    {
        // CONTEXT: Another desktop agent may hold default; keep our non-default registration active.
        tracing::warn!(error = %err, "default BlueZ agent request failed; keeping non-default registration");
    }

    Some(AgentRegistration {
        conn: conn.clone(),
        path,
    })
}

// ---------------------------------------------------------------------------
// Production BlueZ Adapter
// ---------------------------------------------------------------------------

/// Production [`BluetoothAdapter`] backed directly by `BlueZ` via `zbus`.
pub struct BluezBluetoothAdapter {
    conn: Connection,
    adapter_path: OwnedObjectPath,
    _agent: Option<AgentRegistration>,
    discovering: tokio::sync::Mutex<bool>,
}

impl BluezBluetoothAdapter {
    /// Connects to `BlueZ` on System D-Bus, selects the default adapter, and registers the pairing agent.
    ///
    /// # Errors
    ///
    /// Returns [`BluetoothError::Unavailable`] if `BlueZ` is unreachable or no adapter exists.
    pub async fn connect_system(
        event_tx: async_channel::Sender<BackendEvent>,
        registry: PairingRegistry,
    ) -> Result<Self, BluetoothError> {
        let conn = Connection::system()
            .await
            .map_err(|err| BluetoothError::Unavailable(err.to_string()))?;
        let om = ObjectManagerProxy::new(&conn, BLUEZ_SERVICE, BLUEZ_ROOT_PATH)
            .await
            .map_err(|err| BluetoothError::Unavailable(err.to_string()))?;
        let objects = om
            .get_managed_objects()
            .await
            .map_err(|err| BluetoothError::Unavailable(err.to_string()))?;
        let adapter_path = select_default_adapter_path(&objects)
            .ok_or_else(|| BluetoothError::Unavailable("no Bluetooth adapter found".to_owned()))?;
        let agent = register_pairing_agent(&conn, event_tx, registry).await;
        Ok(Self {
            conn,
            adapter_path,
            _agent: agent,
            discovering: tokio::sync::Mutex::new(false),
        })
    }

    /// Subscribes to `BlueZ` `PropertiesChanged` and `ObjectManager` signals.
    ///
    /// # Errors
    ///
    /// Returns [`BluetoothError::Operation`] if D-Bus match rules cannot be registered.
    pub async fn events(
        &self,
    ) -> Result<impl Stream<Item = ()> + Unpin + Send + 'static, BluetoothError> {
        let props_rule = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .sender(BLUEZ_SERVICE)
            .map_err(|err| BluetoothError::Operation(err.to_string()))?
            .interface(IFACE_PROPERTIES)
            .map_err(|err| BluetoothError::Operation(err.to_string()))?
            .member("PropertiesChanged")
            .map_err(|err| BluetoothError::Operation(err.to_string()))?
            .path_namespace(self.adapter_path.as_ref())
            .map_err(|err| BluetoothError::Operation(err.to_string()))?
            .build();

        let om_rule = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .sender(BLUEZ_SERVICE)
            .map_err(|err| BluetoothError::Operation(err.to_string()))?
            .interface(IFACE_OBJECT_MANAGER)
            .map_err(|err| BluetoothError::Operation(err.to_string()))?
            .path(BLUEZ_ROOT_PATH)
            .map_err(|err| BluetoothError::Operation(err.to_string()))?
            .build();

        let props_stream = MessageStream::for_match_rule(props_rule, &self.conn, None)
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()))?
            .filter_map(|msg| std::future::ready(msg.ok().map(|_| ())));

        let om_stream = MessageStream::for_match_rule(om_rule, &self.conn, None)
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()))?
            .filter_map(|msg| std::future::ready(msg.ok().map(|_| ())));

        Ok(futures::stream::select(props_stream, om_stream))
    }

    async fn adapter_proxy(&self) -> Result<Proxy<'_>, BluetoothError> {
        Proxy::new(
            &self.conn,
            BLUEZ_SERVICE,
            self.adapter_path.as_str(),
            IFACE_ADAPTER,
        )
        .await
        .map_err(|err| BluetoothError::Operation(err.to_string()))
    }

    async fn device_proxy(&self, address: &str) -> Result<Proxy<'_>, BluetoothError> {
        let dev_path = device_object_path(self.adapter_path.as_str(), address)?;
        Proxy::new(&self.conn, BLUEZ_SERVICE, dev_path, IFACE_DEVICE)
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()))
    }
}

impl BluetoothAdapter for BluezBluetoothAdapter {
    async fn snapshot(&self) -> Result<BluetoothSnapshot, BackendError> {
        let om = ObjectManagerProxy::new(&self.conn, BLUEZ_SERVICE, BLUEZ_ROOT_PATH)
            .await
            .map_err(|err| BluetoothError::Unavailable(err.to_string()))?;
        let objects = om
            .get_managed_objects()
            .await
            .map_err(|err| BluetoothError::Unavailable(err.to_string()))?;
        parse_snapshot_from_managed_objects(&objects, &self.adapter_path).map_err(Into::into)
    }

    async fn set_powered(&self, powered: bool) -> Result<(), BackendError> {
        let proxy = self.adapter_proxy().await?;
        proxy
            .set_property("Powered", powered)
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()).into())
    }

    async fn set_discoverable(&self, discoverable: bool) -> Result<(), BackendError> {
        let proxy = self.adapter_proxy().await?;
        proxy
            .set_property("Discoverable", discoverable)
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()).into())
    }

    async fn start_discovery(&self) -> Result<(), BackendError> {
        let mut active = self.discovering.lock().await;
        let proxy = self.adapter_proxy().await?;
        match proxy.call::<_, _, ()>("StartDiscovery", &()).await {
            Ok(()) => {
                *active = true;
                Ok(())
            }
            Err(err) if is_zbus_error_name(&err, "org.bluez.Error.InProgress") => {
                *active = true;
                Ok(())
            }
            Err(err) => Err(BluetoothError::Operation(err.to_string()).into()),
        }
    }

    async fn stop_discovery(&self) -> Result<(), BackendError> {
        let mut active = self.discovering.lock().await;
        if !*active {
            return Ok(());
        }
        let proxy = self.adapter_proxy().await?;
        let result = proxy.call::<_, _, ()>("StopDiscovery", &()).await;
        *active = false;
        match result {
            Ok(()) => Ok(()),
            Err(err)
                if is_zbus_error_name(&err, "org.bluez.Error.Failed")
                    && err.to_string().contains("No discovery started") =>
            {
                Ok(())
            }
            Err(err) => Err(BluetoothError::Operation(err.to_string()).into()),
        }
    }

    async fn connect(&self, address: &str) -> Result<(), BackendError> {
        let proxy = self.device_proxy(address).await?;
        proxy
            .call::<_, _, ()>("Connect", &())
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()).into())
    }

    async fn disconnect(&self, address: &str) -> Result<(), BackendError> {
        let proxy = self.device_proxy(address).await?;
        proxy
            .call::<_, _, ()>("Disconnect", &())
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()).into())
    }

    async fn pair_and_connect(&self, address: &str) -> Result<(), BackendError> {
        let proxy = self.device_proxy(address).await?;
        if !proxy.get_property::<bool>("Paired").await.unwrap_or(false) {
            proxy
                .call::<_, _, ()>("Pair", &())
                .await
                .map_err(|err| BluetoothError::Operation(err.to_string()))?;
        }
        let _ = proxy.set_property("Trusted", true).await;
        proxy
            .call::<_, _, ()>("Connect", &())
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()).into())
    }

    async fn remove(&self, address: &str) -> Result<(), BackendError> {
        let dev_path = device_object_path(self.adapter_path.as_str(), address)?;
        let proxy = self.adapter_proxy().await?;
        proxy
            .call::<_, _, ()>("RemoveDevice", &(dev_path.as_ref(),))
            .await
            .map_err(|err| BluetoothError::Operation(err.to_string()).into())
    }
}

// ---------------------------------------------------------------------------
// WirePlumber Audio Profile Provider (`wpctl`)
// ---------------------------------------------------------------------------

/// Production [`BluetoothAudioProfileProvider`] backed strictly by `wpctl`.
#[derive(Copy, Clone, Debug, Default)]
pub struct WpctlAudioProfileProvider;

impl BluetoothAudioProfileProvider for WpctlAudioProfileProvider {
    async fn list_device_profiles(
        &self,
    ) -> Result<HashMap<String, BluetoothAudioState>, BackendError> {
        let output = Command::new("wpctl")
            .args(["list", "audio", "devices"])
            .output()
            .await
            .map_err(|err| BluetoothError::Operation(format!("failed to run wpctl: {err}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(BluetoothError::Operation(format!(
                "wpctl list audio devices failed: {}",
                stderr.trim()
            ))
            .into());
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let bt_devices = parse_wpctl_bluetooth_devices(&stdout);
        let mut profiles_by_mac = HashMap::with_capacity(bt_devices.len());

        for (device_id, mac) in bt_devices {
            let Ok(prof_output) = Command::new("wpctl")
                .args(["get-profile", &device_id.to_string()])
                .output()
                .await
            else {
                continue;
            };
            if !prof_output.status.success() {
                continue;
            }
            let prof_stdout = String::from_utf8_lossy(&prof_output.stdout);
            let mut profiles = parse_wpctl_profiles(&prof_stdout);
            if profiles.is_empty() {
                continue;
            }
            sort_bluetooth_audio_profiles(&mut profiles);
            profiles_by_mac.insert(
                mac,
                BluetoothAudioState {
                    device_id,
                    profiles,
                },
            );
        }

        Ok(profiles_by_mac)
    }

    async fn set_profile(&self, device_id: u32, profile_index: u32) -> Result<(), BackendError> {
        let output = Command::new("wpctl")
            .args([
                "set-profile",
                &device_id.to_string(),
                &profile_index.to_string(),
            ])
            .output()
            .await
            .map_err(|err| BluetoothError::Operation(format!("failed to run wpctl: {err}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr.trim();
            let message = if detail.is_empty() {
                format!("wpctl set-profile exited with {}", output.status)
            } else {
                format!("wpctl set-profile failed: {detail}")
            };
            return Err(BluetoothError::Operation(message).into());
        }
        tokio::time::sleep(AUDIO_PROFILE_SETTLE_DELAY).await;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Bluetooth Service Orchestrator
// ---------------------------------------------------------------------------

/// Orchestrator managing Bluetooth commands, 20s discovery auto-stop, audio profiles, and pairing replies.
pub struct BluetoothService<T: BluetoothAdapter, A: BluetoothAudioProfileProvider> {
    adapter: Arc<T>,
    audio: Arc<A>,
    event_tx: async_channel::Sender<BackendEvent>,
    registry: PairingRegistry,
    scan_deadline: Option<Instant>,
    busy_address: Option<String>,
    last_snapshot: BluetoothSnapshot,
}

impl<T: BluetoothAdapter, A: BluetoothAudioProfileProvider> BluetoothService<T, A> {
    /// Creates a new [`BluetoothService`].
    #[must_use]
    pub fn new(
        adapter: Arc<T>,
        audio: Arc<A>,
        event_tx: async_channel::Sender<BackendEvent>,
        registry: PairingRegistry,
    ) -> Self {
        Self {
            adapter,
            audio,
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

    /// Refreshes adapter/device state, enriches connected devices with `wpctl` audio profiles,
    /// and pushes [`BackendEvent::BtUpdated`].
    pub async fn refresh(&mut self, error_override: Option<String>) {
        match self.adapter.snapshot().await {
            Ok(mut snap) => {
                if snap.adapter.powered && snap.devices.iter().any(|d| d.connected) {
                    match self.audio.list_device_profiles().await {
                        Ok(mut audio_map) => {
                            for dev in &mut snap.devices {
                                if dev.connected
                                    && let Ok(mac) = normalize_mac_address(&dev.address)
                                {
                                    dev.audio = audio_map.remove(&mac);
                                }
                            }
                        }
                        Err(err) => {
                            // CONTEXT: Graceful degradation when wpctl is unavailable or older.
                            tracing::debug!(error = %err, "wpctl audio profile lookup unavailable");
                        }
                    }
                }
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
            BluetoothCommand::Refresh => {}
            BluetoothCommand::SetAudioProfile {
                address,
                profile_index,
            } => {
                error = self.run_set_audio_profile(address, profile_index).await;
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

    async fn run_set_audio_profile(
        &mut self,
        address: String,
        profile_index: u32,
    ) -> Option<String> {
        self.busy_address = Some(address.clone());
        self.last_snapshot.busy_address = Some(address.clone());
        let _ = self
            .event_tx
            .send(BackendEvent::BtUpdated(Box::new(
                self.last_snapshot.clone(),
            )))
            .await;

        let norm_target = match normalize_mac_address(&address) {
            Ok(mac) => mac,
            Err(err) => {
                self.busy_address = None;
                return Some(err.to_string());
            }
        };

        let cached_device_id = self.last_snapshot.devices.iter().find_map(|dev| {
            let mac = normalize_mac_address(&dev.address).ok()?;
            (mac == norm_target).then_some(dev.audio.as_ref()?.device_id)
        });

        let device_id = match cached_device_id {
            Some(id) => id,
            None => match self.audio.list_device_profiles().await {
                Ok(map) => {
                    if let Some(state) = map.get(&norm_target) {
                        state.device_id
                    } else {
                        self.busy_address = None;
                        return Some(
                            BluetoothError::Operation(format!(
                                "no audio device found for {norm_target}"
                            ))
                            .to_string(),
                        );
                    }
                }
                Err(err) => {
                    self.busy_address = None;
                    return Some(err.to_string());
                }
            },
        };

        let result = self.audio.set_profile(device_id, profile_index).await;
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
        match BluezBluetoothAdapter::connect_system(event_tx.clone(), registry.clone()).await {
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
                            if let Ok(reconnected) = BluezBluetoothAdapter::connect_system(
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
    adapter: Arc<BluezBluetoothAdapter>,
    registry: PairingRegistry,
    mut cmd_rx: mpsc::UnboundedReceiver<BluetoothCommand>,
    event_tx: async_channel::Sender<BackendEvent>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let audio = Arc::new(WpctlAudioProfileProvider);
    let mut service =
        BluetoothService::new(Arc::clone(&adapter), audio, event_tx, registry.clone());
    service.refresh(None).await;

    let mut bt_events = adapter.events().await.ok();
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
    mod bluez_helpers {
        use std::collections::HashMap;

        use zbus::fdo::ManagedObjects;
        use zbus::names::OwnedInterfaceName;
        use zbus::zvariant::{OwnedObjectPath, OwnedValue, Str};

        use crate::backend::bluetooth::{
            IFACE_ADAPTER, IFACE_BATTERY, IFACE_DEVICE, device_object_path, mac_from_device_path,
            normalize_mac_address, parse_snapshot_from_managed_objects,
            select_default_adapter_path,
        };

        fn obj_path(path: &str) -> OwnedObjectPath {
            let parsed = OwnedObjectPath::try_from(path);
            assert!(parsed.is_ok(), "invalid test object path: {path}");
            parsed.unwrap_or_default()
        }

        fn iface_name(name: &str) -> OwnedInterfaceName {
            let parsed = OwnedInterfaceName::try_from(name);
            assert!(parsed.is_ok(), "invalid test interface name: {name}");
            parsed.unwrap_or_else(|_| {
                OwnedInterfaceName::from(zbus::names::InterfaceName::from_static_str_unchecked(
                    "org.example.Invalid",
                ))
            })
        }

        fn str_val(s: &str) -> OwnedValue {
            OwnedValue::from(Str::from(s.to_owned()))
        }

        #[test]
        fn normalizes_and_validates_mac_addresses() {
            assert_eq!(
                normalize_mac_address("aa:bb:cc:dd:ee:ff").ok().as_deref(),
                Some("AA:BB:CC:DD:EE:FF")
            );
            assert_eq!(
                normalize_mac_address(" 01:23:45:67:89:ab ").ok().as_deref(),
                Some("01:23:45:67:89:AB")
            );
            assert!(normalize_mac_address("AA:BB:CC:DD:EE").is_err());
            assert!(normalize_mac_address("ZZ:BB:CC:DD:EE:FF").is_err());
            assert!(normalize_mac_address("AA-BB-CC-DD-EE-FF").is_err());
        }

        #[test]
        fn builds_and_parses_device_object_paths() {
            let path = device_object_path("/org/bluez/hci0", "aa:bb:cc:dd:ee:ff");
            assert_eq!(
                path.as_ref().ok().map(|p| p.as_str()),
                Some("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF")
            );
            assert_eq!(
                mac_from_device_path("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF").as_deref(),
                Some("AA:BB:CC:DD:EE:FF")
            );
            assert_eq!(mac_from_device_path("/org/bluez/hci0"), None);
            assert_eq!(mac_from_device_path("/org/bluez/hci0/dev_INVALID"), None);
        }

        #[test]
        fn selects_hci0_or_lexicographically_first_adapter() {
            let mut empty = ManagedObjects::new();
            assert_eq!(select_default_adapter_path(&empty), None);

            let mut adapter_map = HashMap::new();
            adapter_map.insert(iface_name(IFACE_ADAPTER), HashMap::new());
            empty.insert(obj_path("/org/bluez/hci2"), adapter_map.clone());
            empty.insert(obj_path("/org/bluez/hci1"), adapter_map.clone());
            assert_eq!(
                select_default_adapter_path(&empty)
                    .as_ref()
                    .map(|p| p.as_str()),
                Some("/org/bluez/hci1")
            );

            empty.insert(obj_path("/org/bluez/hci0"), adapter_map);
            assert_eq!(
                select_default_adapter_path(&empty)
                    .as_ref()
                    .map(|p| p.as_str()),
                Some("/org/bluez/hci0")
            );
        }

        #[test]
        fn parses_snapshot_with_battery_and_ignores_nested_objects() {
            let mut objects = ManagedObjects::new();

            let mut hci0_props = HashMap::new();
            hci0_props.insert("Alias".to_owned(), str_val("Laptop"));
            hci0_props.insert("Address".to_owned(), str_val("11:22:33:44:55:66"));
            hci0_props.insert("Powered".to_owned(), OwnedValue::from(true));
            hci0_props.insert("Discoverable".to_owned(), OwnedValue::from(false));
            hci0_props.insert("Discovering".to_owned(), OwnedValue::from(true));
            let mut hci0_ifaces = HashMap::new();
            hci0_ifaces.insert(iface_name(IFACE_ADAPTER), hci0_props);
            objects.insert(obj_path("/org/bluez/hci0"), hci0_ifaces);

            let mut dev_props = HashMap::new();
            dev_props.insert("Address".to_owned(), str_val("AA:BB:CC:DD:EE:FF"));
            dev_props.insert("Alias".to_owned(), str_val("Headphones"));
            dev_props.insert("Name".to_owned(), str_val("WH-1000XM5"));
            dev_props.insert("Icon".to_owned(), str_val("audio-headset"));
            dev_props.insert("Connected".to_owned(), OwnedValue::from(true));
            dev_props.insert("Paired".to_owned(), OwnedValue::from(true));
            dev_props.insert("Trusted".to_owned(), OwnedValue::from(true));
            let mut bat_props = HashMap::new();
            bat_props.insert("Percentage".to_owned(), OwnedValue::from(85u8));
            let mut dev_ifaces = HashMap::new();
            dev_ifaces.insert(iface_name(IFACE_DEVICE), dev_props);
            dev_ifaces.insert(iface_name(IFACE_BATTERY), bat_props);
            objects.insert(
                obj_path("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF"),
                dev_ifaces,
            );

            // Nested GATT child object should be ignored.
            let mut gatt_ifaces = HashMap::new();
            let mut gatt_props = HashMap::new();
            gatt_props.insert("Alias".to_owned(), str_val("GattChild"));
            gatt_ifaces.insert(iface_name(IFACE_DEVICE), gatt_props);
            objects.insert(
                obj_path("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/service0001"),
                gatt_ifaces,
            );

            // Device on another adapter should be ignored.
            let mut other_ifaces = HashMap::new();
            let mut other_props = HashMap::new();
            other_props.insert("Alias".to_owned(), str_val("OtherAdapterDev"));
            other_props.insert("Address".to_owned(), str_val("00:11:22:33:44:55"));
            other_ifaces.insert(iface_name(IFACE_DEVICE), other_props);
            objects.insert(
                obj_path("/org/bluez/hci1/dev_00_11_22_33_44_55"),
                other_ifaces,
            );

            let snap = parse_snapshot_from_managed_objects(&objects, &obj_path("/org/bluez/hci0"));
            assert!(snap.is_ok());
            if let Ok(snap) = snap {
                assert!(snap.adapter.present);
                assert_eq!(snap.adapter.alias, "Laptop");
                assert_eq!(snap.adapter.address, "11:22:33:44:55:66");
                assert!(snap.adapter.powered);
                assert!(!snap.adapter.discoverable);
                assert!(snap.adapter.discovering);
                assert_eq!(snap.devices.len(), 1);
                let dev = &snap.devices[0];
                assert_eq!(dev.address, "AA:BB:CC:DD:EE:FF");
                assert_eq!(dev.alias, "Headphones");
                assert_eq!(dev.name.as_deref(), Some("WH-1000XM5"));
                assert_eq!(dev.icon.as_deref(), Some("audio-headset"));
                assert!(dev.connected);
                assert!(dev.paired);
                assert!(dev.trusted);
                assert_eq!(dev.battery_percent, Some(85));
            }
        }
    }

    mod bluetooth_service {
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};

        use crate::backend::bluetooth::{BluetoothCommand, BluetoothService, PairingRegistry};
        use crate::backend::traits::{
            BackendError, BluetoothAdapter, BluetoothAudioProfileProvider, BluetoothError,
        };
        use crate::models::{
            BackendEvent, BluetoothAdapterState, BluetoothAudioProfile, BluetoothAudioState,
            BluetoothDeviceItem, BluetoothSnapshot, PairingDecision,
        };

        struct FakeBluetoothAdapter {
            calls: Mutex<Vec<String>>,
            devices: Mutex<Vec<BluetoothDeviceItem>>,
        }

        impl FakeBluetoothAdapter {
            fn new() -> Self {
                Self {
                    calls: Mutex::new(Vec::new()),
                    devices: Mutex::new(Vec::new()),
                }
            }

            fn with_devices(devices: Vec<BluetoothDeviceItem>) -> Self {
                Self {
                    calls: Mutex::new(Vec::new()),
                    devices: Mutex::new(devices),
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

        struct FakeAudioProfileProvider {
            profiles: Mutex<HashMap<String, BluetoothAudioState>>,
            calls: Mutex<Vec<(u32, u32)>>,
            fail_list: bool,
            fail_set: bool,
        }

        impl FakeAudioProfileProvider {
            fn empty() -> Self {
                Self {
                    profiles: Mutex::new(HashMap::new()),
                    calls: Mutex::new(Vec::new()),
                    fail_list: false,
                    fail_set: false,
                }
            }

            fn with_profiles(profiles: HashMap<String, BluetoothAudioState>) -> Self {
                Self {
                    profiles: Mutex::new(profiles),
                    calls: Mutex::new(Vec::new()),
                    fail_list: false,
                    fail_set: false,
                }
            }

            fn recorded_calls(&self) -> Vec<(u32, u32)> {
                self.calls.lock().map_or_else(|_| Vec::new(), |g| g.clone())
            }
        }

        impl BluetoothAudioProfileProvider for FakeAudioProfileProvider {
            fn list_device_profiles(
                &self,
            ) -> impl std::future::Future<
                Output = Result<HashMap<String, BluetoothAudioState>, BackendError>,
            > + Send {
                let res = if self.fail_list {
                    Err(BluetoothError::Operation("wpctl missing".to_owned()).into())
                } else {
                    Ok(self
                        .profiles
                        .lock()
                        .map_or_else(|_| HashMap::new(), |g| g.clone()))
                };
                std::future::ready(res)
            }

            fn set_profile(
                &self,
                device_id: u32,
                profile_index: u32,
            ) -> impl std::future::Future<Output = Result<(), BackendError>> + Send {
                if let Ok(mut guard) = self.calls.lock() {
                    guard.push((device_id, profile_index));
                }
                let res = if self.fail_set {
                    Err(BluetoothError::Operation("set-profile failed".to_owned()).into())
                } else {
                    Ok(())
                };
                std::future::ready(res)
            }
        }

        fn sample_device(address: &str, connected: bool) -> BluetoothDeviceItem {
            BluetoothDeviceItem {
                address: address.to_owned(),
                alias: "Headphones".to_owned(),
                name: Some("Headphones".to_owned()),
                icon: Some("audio-headphones".to_owned()),
                connected,
                paired: true,
                trusted: true,
                battery_percent: Some(80),
                audio: None,
            }
        }

        fn sample_audio_state(device_id: u32) -> BluetoothAudioState {
            BluetoothAudioState {
                device_id,
                profiles: vec![
                    BluetoothAudioProfile {
                        index: 131_076,
                        description: "High Fidelity Playback (A2DP Sink, codec AAC)".to_owned(),
                        active: true,
                        available: true,
                        priority: 133,
                    },
                    BluetoothAudioProfile {
                        index: 196_865,
                        description: "Headset Head Unit (HSP/HFP, codec MSBC)".to_owned(),
                        active: false,
                        available: true,
                        priority: 6,
                    },
                ],
            }
        }

        impl BluetoothAdapter for FakeBluetoothAdapter {
            fn snapshot(
                &self,
            ) -> impl std::future::Future<Output = Result<BluetoothSnapshot, BackendError>> + Send
            {
                let devices = self
                    .devices
                    .lock()
                    .map_or_else(|_| Vec::new(), |g| g.clone());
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
                    devices,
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
            let audio = Arc::new(FakeAudioProfileProvider::empty());
            let (tx, rx) = async_channel::unbounded();
            let mut service =
                BluetoothService::new(Arc::clone(&adapter), audio, tx, PairingRegistry::default());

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
            let audio = Arc::new(FakeAudioProfileProvider::empty());
            let (event_tx, _event_rx) = async_channel::unbounded();
            let mut service = BluetoothService::new(adapter, audio, event_tx, registry);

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
            let audio = Arc::new(FakeAudioProfileProvider::empty());
            let (tx, _rx) = async_channel::unbounded();
            let mut service =
                BluetoothService::new(Arc::clone(&adapter), audio, tx, PairingRegistry::default());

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

        #[tokio::test]
        async fn attaches_audio_profiles_only_to_connected_devices() {
            let connected_mac = "24:01:6F:A1:9C:B6";
            let disconnected_mac = "AA:BB:CC:DD:EE:FF";
            let adapter = Arc::new(FakeBluetoothAdapter::with_devices(vec![
                sample_device(connected_mac, true),
                sample_device(disconnected_mac, false),
            ]));
            let mut map = HashMap::new();
            map.insert(connected_mac.to_owned(), sample_audio_state(114));
            map.insert(disconnected_mac.to_owned(), sample_audio_state(115));
            let audio = Arc::new(FakeAudioProfileProvider::with_profiles(map));
            let (tx, rx) = async_channel::unbounded();
            let mut service = BluetoothService::new(adapter, audio, tx, PairingRegistry::default());

            service.refresh(None).await;

            let event = rx.try_recv().ok();
            let Some(BackendEvent::BtUpdated(snap)) = event else {
                panic!("expected BtUpdated event");
            };
            assert!(snap.devices[0].audio.is_some());
            assert_eq!(
                snap.devices[0].audio.as_ref().map(|a| a.device_id),
                Some(114)
            );
            assert!(snap.devices[1].audio.is_none());
            assert!(snap.error.is_none());
        }

        #[tokio::test]
        async fn degrades_gracefully_when_wpctl_lookup_fails() {
            let adapter = Arc::new(FakeBluetoothAdapter::with_devices(vec![sample_device(
                "24:01:6F:A1:9C:B6",
                true,
            )]));
            let audio = Arc::new(FakeAudioProfileProvider {
                profiles: Mutex::new(HashMap::new()),
                calls: Mutex::new(Vec::new()),
                fail_list: true,
                fail_set: false,
            });
            let (tx, rx) = async_channel::unbounded();
            let mut service = BluetoothService::new(adapter, audio, tx, PairingRegistry::default());

            service.refresh(None).await;

            let Some(BackendEvent::BtUpdated(snap)) = rx.try_recv().ok() else {
                panic!("expected BtUpdated event");
            };
            assert_eq!(snap.devices.len(), 1);
            assert!(snap.devices[0].audio.is_none());
            assert!(snap.error.is_none());
        }

        #[tokio::test]
        async fn switches_audio_profile_and_reports_errors() {
            let mac = "24:01:6F:A1:9C:B6";
            let adapter = Arc::new(FakeBluetoothAdapter::with_devices(vec![sample_device(
                mac, true,
            )]));
            let mut map = HashMap::new();
            map.insert(mac.to_owned(), sample_audio_state(114));
            let audio = Arc::new(FakeAudioProfileProvider::with_profiles(map));
            let (tx, rx) = async_channel::unbounded();
            let mut service = BluetoothService::new(
                Arc::clone(&adapter),
                Arc::clone(&audio),
                tx,
                PairingRegistry::default(),
            );

            service.refresh(None).await;
            let _ = rx.try_recv();

            service
                .handle_command(BluetoothCommand::SetAudioProfile {
                    address: mac.to_owned(),
                    profile_index: 196_865,
                })
                .await;

            assert_eq!(audio.recorded_calls(), vec![(114, 196_865)]);
            // Drains busy snapshot, checks final refresh snapshot has no error.
            let _ = rx.try_recv();
            let Some(BackendEvent::BtUpdated(done)) = rx.try_recv().ok() else {
                panic!("expected final BtUpdated event");
            };
            assert!(done.error.is_none());
            assert!(done.busy_address.is_none());

            // Missing audio card reports an error.
            service
                .handle_command(BluetoothCommand::SetAudioProfile {
                    address: "00:11:22:33:44:55".to_owned(),
                    profile_index: 0,
                })
                .await;
            let _ = rx.try_recv();
            let Some(BackendEvent::BtUpdated(err_snap)) = rx.try_recv().ok() else {
                panic!("expected error BtUpdated event");
            };
            assert!(err_snap.error.is_some());
        }

        #[tokio::test]
        async fn reports_error_when_set_profile_fails() {
            let mac = "24:01:6F:A1:9C:B6";
            let adapter = Arc::new(FakeBluetoothAdapter::with_devices(vec![sample_device(
                mac, true,
            )]));
            let mut map = HashMap::new();
            map.insert(mac.to_owned(), sample_audio_state(114));
            let audio = Arc::new(FakeAudioProfileProvider {
                profiles: Mutex::new(map),
                calls: Mutex::new(Vec::new()),
                fail_list: false,
                fail_set: true,
            });
            let (tx, rx) = async_channel::unbounded();
            let mut service = BluetoothService::new(adapter, audio, tx, PairingRegistry::default());

            service
                .handle_command(BluetoothCommand::SetAudioProfile {
                    address: mac.to_owned(),
                    profile_index: 196_865,
                })
                .await;

            let _ = rx.try_recv();
            let Some(BackendEvent::BtUpdated(err_snap)) = rx.try_recv().ok() else {
                panic!("expected error BtUpdated event");
            };
            assert!(
                err_snap
                    .error
                    .as_deref()
                    .is_some_and(|e| e.contains("set-profile failed"))
            );
        }

        #[test]
        fn formats_bluetooth_error_display() {
            let err: BackendError = BluetoothError::InvalidAddress("bad".to_owned()).into();
            assert_eq!(err.to_string(), "invalid Bluetooth address `bad`");
        }
    }
}
