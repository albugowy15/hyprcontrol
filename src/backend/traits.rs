//! Error hierarchy, trait boundaries, and mock client for the backend layer.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

use thiserror::Error;

use crate::ipc::IpcError;
use crate::models::{
    AudioMeterScope, AudioSnapshot, BackendCommand, BackendEvent, BatteryMetrics,
    BluetoothAudioState, BluetoothSnapshot, PairingDecision, PowerProfileBackendKind,
    PowerProfileState, WifiSnapshot,
};

/// Errors produced by the Wi-Fi backend adapter or service.
#[derive(Debug, Error)]
pub enum WifiError {
    /// Failed to connect to `NetworkManager` over D-Bus.
    #[error("NetworkManager unavailable: {0}")]
    Unavailable(String),
    /// A Wi-Fi operation returned an error.
    #[error("Wi-Fi operation failed: {0}")]
    Operation(String),
}

/// Errors produced by the Bluetooth backend adapter or service.
#[derive(Debug, Error)]
pub enum BluetoothError {
    /// Failed to connect to `BlueZ` or find a default adapter.
    #[error("Bluetooth unavailable: {0}")]
    Unavailable(String),
    /// Supplied MAC address could not be parsed.
    #[error("invalid Bluetooth address `{0}`")]
    InvalidAddress(String),
    /// A Bluetooth operation returned an error.
    #[error("Bluetooth operation failed: {0}")]
    Operation(String),
}

/// Errors produced by the Battery & Power Profile backend.
#[derive(Debug, Error)]
pub enum BatteryError {
    /// No battery device could be read from `UPower` or sysfs.
    #[error("battery telemetry unavailable: {0}")]
    Unavailable(String),
    /// Reading or switching a power profile failed.
    #[error("power profile operation failed: {0}")]
    Profile(String),
}

/// Errors produced by the native `PipeWire` audio backend.
#[derive(Debug, Error)]
pub enum AudioError {
    /// Failed to connect to `PipeWire` or initialize the main loop.
    #[error("PipeWire unavailable: {0}")]
    Unavailable(String),
    /// A `PipeWire` audio control operation failed.
    #[error("audio operation failed: {0}")]
    Operation(String),
}

/// Top-level error type returned across the backend boundary.
#[derive(Debug, Error)]
pub enum BackendError {
    /// Wi-Fi subsystem error.
    #[error(transparent)]
    Wifi(#[from] WifiError),
    /// Bluetooth subsystem error.
    #[error(transparent)]
    Bluetooth(#[from] BluetoothError),
    /// Battery or power profile subsystem error.
    #[error(transparent)]
    Battery(#[from] BatteryError),
    /// Native `PipeWire` audio subsystem error.
    #[error(transparent)]
    Audio(#[from] AudioError),
    /// Single-instance IPC error.
    #[error(transparent)]
    Ipc(#[from] IpcError),
    /// Backend command channel is no longer accepting commands.
    #[error("backend command channel closed")]
    ChannelClosed,
    /// Failed to initialize the Tokio runtime.
    #[error("failed to initialize async runtime: {0}")]
    RuntimeInit(#[source] std::io::Error),
}

/// UI-facing handle for sending commands to the backend and receiving push events.
pub trait BackendClient: Send + Sync + 'static {
    /// Enqueues a [`BackendCommand`] for asynchronous execution.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::ChannelClosed`] if the backend runtime has stopped.
    fn send(&self, cmd: BackendCommand) -> Result<(), BackendError>;

    /// Returns a cloned receiver for pushed [`BackendEvent`] updates.
    fn events(&self) -> async_channel::Receiver<BackendEvent>;

    /// Triggers an immediate Wi-Fi scan.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn scan_wifi(&self) -> Result<(), BackendError> {
        self.send(BackendCommand::WifiScan)
    }

    /// Toggles the Wi-Fi radio power state.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn set_wifi_enabled(&self, enabled: bool) -> Result<(), BackendError> {
        self.send(BackendCommand::WifiSetEnabled(enabled))
    }

    /// Connects to a Wi-Fi network with an optional pre-shared key.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn connect_wifi(
        &self,
        ssid: String,
        interface: String,
        password: Option<String>,
    ) -> Result<(), BackendError> {
        self.send(BackendCommand::WifiConnect {
            ssid,
            interface,
            password,
        })
    }

    /// Disconnects the active Wi-Fi connection.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn disconnect_wifi(&self, interface: Option<String>) -> Result<(), BackendError> {
        self.send(BackendCommand::WifiDisconnect { interface })
    }

    /// Deletes a saved Wi-Fi connection profile by SSID.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn forget_wifi(&self, ssid: String) -> Result<(), BackendError> {
        self.send(BackendCommand::WifiForget { ssid })
    }

    /// Powers the Bluetooth adapter on or off.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn set_bt_powered(&self, powered: bool) -> Result<(), BackendError> {
        self.send(BackendCommand::BtSetPowered(powered))
    }

    /// Toggles Bluetooth adapter discoverability.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn set_bt_discoverable(&self, discoverable: bool) -> Result<(), BackendError> {
        self.send(BackendCommand::BtSetDiscoverable(discoverable))
    }

    /// Starts (`true`) or stops (`false`) Bluetooth device discovery.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn set_bt_scanning(&self, scanning: bool) -> Result<(), BackendError> {
        self.send(BackendCommand::BtSetScanning(scanning))
    }

    /// Connects to a paired Bluetooth device.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn bt_connect(&self, address: String) -> Result<(), BackendError> {
        self.send(BackendCommand::BtConnect(address))
    }

    /// Disconnects a connected Bluetooth device.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn bt_disconnect(&self, address: String) -> Result<(), BackendError> {
        self.send(BackendCommand::BtDisconnect(address))
    }

    /// Pairs, trusts, and connects a newly discovered Bluetooth device.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn bt_pair_and_connect(&self, address: String) -> Result<(), BackendError> {
        self.send(BackendCommand::BtPairAndConnect(address))
    }

    /// Removes (unpairs) a Bluetooth device.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn bt_remove(&self, address: String) -> Result<(), BackendError> {
        self.send(BackendCommand::BtRemove(address))
    }

    /// Replies to a pending `BlueZ` pairing prompt.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn bt_pairing_reply(&self, id: u64, decision: PairingDecision) -> Result<(), BackendError> {
        self.send(BackendCommand::BtPairingReply { id, decision })
    }

    /// Requests an immediate Bluetooth and audio profile refresh.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn bt_refresh(&self) -> Result<(), BackendError> {
        self.send(BackendCommand::BtRefresh)
    }

    /// Switches the `WirePlumber` audio profile for a connected Bluetooth device.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn bt_set_audio_profile(
        &self,
        address: String,
        profile_index: u32,
    ) -> Result<(), BackendError> {
        self.send(BackendCommand::BtSetAudioProfile {
            address,
            profile_index,
        })
    }

    /// Requests an immediate battery and power profile refresh.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn refresh_battery(&self) -> Result<(), BackendError> {
        self.send(BackendCommand::BatteryRefresh)
    }

    /// Switches the active system power profile.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn set_power_profile(&self, profile: String) -> Result<(), BackendError> {
        self.send(BackendCommand::PowerProfileSet(profile))
    }

    /// Requests an immediate `PipeWire` audio refresh.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_refresh(&self) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioRefresh)
    }

    /// Updates which audio nodes have passive peak meter streams attached.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_set_meter_scope(&self, scope: AudioMeterScope) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioSetMeterScope(scope))
    }

    /// Sets volume (`0..=150%`) for an output device (`Audio/Sink`).
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_set_sink_volume(&self, id: u32, volume_percent: u16) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioSetSinkVolume { id, volume_percent })
    }

    /// Sets mute state for an output device (`Audio/Sink`).
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_set_sink_mute(&self, id: u32, muted: bool) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioSetSinkMute { id, muted })
    }

    /// Sets the system default output device by `node.name`.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_set_default_sink(&self, name: String) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioSetDefaultSink(name))
    }

    /// Sets volume (`0..=150%`) for an input device (`Audio/Source`).
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_set_source_volume(&self, id: u32, volume_percent: u16) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioSetSourceVolume { id, volume_percent })
    }

    /// Sets mute state for an input device (`Audio/Source`).
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_set_source_mute(&self, id: u32, muted: bool) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioSetSourceMute { id, muted })
    }

    /// Sets the system default input device by `node.name`.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_set_default_source(&self, name: String) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioSetDefaultSource(name))
    }

    /// Sets volume (`0..=150%`) for a playback application stream.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_set_playback_stream_volume(
        &self,
        id: u32,
        volume_percent: u16,
    ) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioSetPlaybackStreamVolume { id, volume_percent })
    }

    /// Sets mute state for a playback application stream.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_set_playback_stream_mute(&self, id: u32, muted: bool) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioSetPlaybackStreamMute { id, muted })
    }

    /// Moves a playback stream to the output device with `sink_serial`.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_move_playback_stream(
        &self,
        stream_id: u32,
        sink_serial: u64,
    ) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioMovePlaybackStream {
            stream_id,
            sink_serial,
        })
    }

    /// Sets volume (`0..=150%`) for a recording application stream.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_set_recording_stream_volume(
        &self,
        id: u32,
        volume_percent: u16,
    ) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioSetRecordingStreamVolume { id, volume_percent })
    }

    /// Sets mute state for a recording application stream.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_set_recording_stream_mute(&self, id: u32, muted: bool) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioSetRecordingStreamMute { id, muted })
    }

    /// Moves a recording stream to the input device with `source_serial`.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_move_recording_stream(
        &self,
        stream_id: u32,
        source_serial: u64,
    ) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioMoveRecordingStream {
            stream_id,
            source_serial,
        })
    }

    /// Switches the active `PipeWire` profile for an audio card.
    ///
    /// # Errors
    ///
    /// Returns an error if the command channel is closed.
    fn audio_set_card_profile(
        &self,
        device_id: u32,
        profile_index: u32,
    ) -> Result<(), BackendError> {
        self.send(BackendCommand::AudioSetCardProfile {
            device_id,
            profile_index,
        })
    }
}

/// Low-level Wi-Fi operations abstracted for testability.
pub trait WifiAdapter: Send + Sync {
    /// Reads the current Wi-Fi radio state and deduplicated network list.
    fn snapshot(&self) -> impl Future<Output = Result<WifiSnapshot, BackendError>> + Send;

    /// Enables or disables the Wi-Fi software radio switch.
    fn set_enabled(&self, enabled: bool) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Requests an access point scan.
    fn scan(&self) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Connects to `ssid` using either a saved profile/open network or `password`.
    fn connect(
        &self,
        ssid: &str,
        interface: Option<&str>,
        password: Option<&str>,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Disconnects the active Wi-Fi connection.
    fn disconnect(
        &self,
        interface: Option<&str>,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Deletes a saved Wi-Fi profile matching `ssid`.
    fn forget(&self, ssid: &str) -> impl Future<Output = Result<(), BackendError>> + Send;
}

/// Low-level Bluetooth adapter operations abstracted for testability.
pub trait BluetoothAdapter: Send + Sync {
    /// Reads adapter state and known/discovered devices.
    fn snapshot(&self) -> impl Future<Output = Result<BluetoothSnapshot, BackendError>> + Send;

    /// Powers the adapter on or off.
    fn set_powered(&self, powered: bool) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Toggles adapter discoverability.
    fn set_discoverable(
        &self,
        discoverable: bool,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Starts `BlueZ` device discovery.
    fn start_discovery(&self) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Stops `BlueZ` device discovery.
    fn stop_discovery(&self) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Connects to a paired device.
    fn connect(&self, address: &str) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Disconnects a connected device.
    fn disconnect(&self, address: &str) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Pairs, trusts, and connects a device.
    fn pair_and_connect(
        &self,
        address: &str,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Removes a device from the adapter.
    fn remove(&self, address: &str) -> impl Future<Output = Result<(), BackendError>> + Send;
}

/// Low-level Bluetooth audio profile provider abstracted for testability.
pub trait BluetoothAudioProfileProvider: Send + Sync {
    /// Lists `WirePlumber` audio profiles keyed by uppercase Bluetooth MAC address.
    fn list_device_profiles(
        &self,
    ) -> impl Future<Output = Result<HashMap<String, BluetoothAudioState>, BackendError>> + Send;

    /// Switches the active profile for `WirePlumber` `device_id` to `profile_index`.
    fn set_profile(
        &self,
        device_id: u32,
        profile_index: u32,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;
}

/// Low-level battery telemetry reader abstracted for testability.
pub trait BatteryReader: Send + Sync {
    /// Reads current battery metrics.
    fn read_metrics(&self) -> impl Future<Output = Result<BatteryMetrics, BackendError>> + Send;
}

/// Low-level system power profile provider (`asusctl` or `powerprofilesdaemon`).
pub trait PowerProfileProvider: Send + Sync {
    /// Identifies which backend implementation is active.
    fn kind(&self) -> PowerProfileBackendKind;

    /// Reads the currently active and available profiles.
    fn read_state(&self) -> impl Future<Output = Result<PowerProfileState, BackendError>> + Send;

    /// Switches the active profile to `profile`.
    fn set_profile(&self, profile: &str) -> impl Future<Output = Result<(), BackendError>> + Send;
}

/// Low-level native `PipeWire` audio operations abstracted for testability.
pub trait AudioAdapter: Send + Sync {
    /// Reads the current audio graph snapshot.
    fn snapshot(&self) -> impl Future<Output = Result<AudioSnapshot, BackendError>> + Send;

    /// Updates the active peak metering scope.
    fn set_meter_scope(
        &self,
        scope: AudioMeterScope,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Sets volume (`0..=150%`) for an output device.
    fn set_sink_volume(
        &self,
        id: u32,
        volume_percent: u16,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Sets mute state for an output device.
    fn set_sink_mute(
        &self,
        id: u32,
        muted: bool,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Sets the system default output device by `node.name`.
    fn set_default_sink(&self, name: &str)
    -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Sets volume (`0..=150%`) for an input device.
    fn set_source_volume(
        &self,
        id: u32,
        volume_percent: u16,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Sets mute state for an input device.
    fn set_source_mute(
        &self,
        id: u32,
        muted: bool,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Sets the system default input device by `node.name`.
    fn set_default_source(
        &self,
        name: &str,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Sets volume (`0..=150%`) for a playback stream.
    fn set_playback_stream_volume(
        &self,
        id: u32,
        volume_percent: u16,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Sets mute state for a playback stream.
    fn set_playback_stream_mute(
        &self,
        id: u32,
        muted: bool,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Routes a playback stream to the sink with `sink_serial`.
    fn move_playback_stream(
        &self,
        stream_id: u32,
        sink_serial: u64,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Sets volume (`0..=150%`) for a recording stream.
    fn set_recording_stream_volume(
        &self,
        id: u32,
        volume_percent: u16,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Sets mute state for a recording stream.
    fn set_recording_stream_mute(
        &self,
        id: u32,
        muted: bool,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Routes a recording stream to the source with `source_serial`.
    fn move_recording_stream(
        &self,
        stream_id: u32,
        source_serial: u64,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Switches the active `PipeWire` profile for an audio card (`PipeWire:Interface:Device`).
    fn set_card_profile(
        &self,
        device_id: u32,
        profile_index: u32,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;
}

/// In-memory [`BackendClient`] recording sent commands and exposing an event injector.
///
/// Useful for unit and integration tests without Tokio or D-Bus.
#[derive(Clone)]
pub struct MockBackendClient {
    commands: Arc<Mutex<Vec<BackendCommand>>>,
    event_tx: async_channel::Sender<BackendEvent>,
    event_rx: async_channel::Receiver<BackendEvent>,
}

impl Default for MockBackendClient {
    fn default() -> Self {
        Self::new()
    }
}

impl MockBackendClient {
    /// Creates a new [`MockBackendClient`] with an unbounded event channel.
    #[must_use]
    pub fn new() -> Self {
        let (event_tx, event_rx) = async_channel::unbounded();
        Self {
            commands: Arc::new(Mutex::new(Vec::new())),
            event_tx,
            event_rx,
        }
    }

    /// Returns a cloned sender for injecting synthetic [`BackendEvent`] values.
    #[must_use]
    pub fn event_sender(&self) -> async_channel::Sender<BackendEvent> {
        self.event_tx.clone()
    }

    /// Returns a snapshot of all commands recorded so far.
    #[must_use]
    pub fn recorded_commands(&self) -> Vec<BackendCommand> {
        self.commands
            .lock()
            .map_or_else(|_| Vec::new(), |guard| guard.clone())
    }
}

impl BackendClient for MockBackendClient {
    fn send(&self, cmd: BackendCommand) -> Result<(), BackendError> {
        let mut guard = self
            .commands
            .lock()
            .map_err(|_| BackendError::ChannelClosed)?;
        guard.push(cmd);
        Ok(())
    }

    fn events(&self) -> async_channel::Receiver<BackendEvent> {
        self.event_rx.clone()
    }
}
