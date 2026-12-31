//! Dedicated Tokio backend runtime hosting Wi-Fi, Bluetooth, Battery, Audio, and IPC workers.

pub mod audio;
pub mod battery;
pub mod bluetooth;
pub mod traits;
pub mod wifi;

use std::sync::Arc;

use tokio::runtime::{Builder, Runtime};
use tokio::sync::{mpsc, watch};

use crate::backend::audio::{AudioCommand, PipeWireAudioProfileProvider, run_audio_worker};
use crate::backend::battery::{BatteryCommand, run_battery_worker};
use crate::backend::bluetooth::{BluetoothCommand, run_bluetooth_worker};
use crate::backend::traits::{BackendClient, BackendError};
use crate::backend::wifi::{WifiCommand, run_wifi_worker};
use crate::ipc::{SocketGuard, bind_ipc_listener, run_ipc_server, socket_path};
use crate::models::{BackendCommand, BackendEvent};

/// Production [`BackendClient`] forwarding commands to the Tokio runtime.
pub struct TokioBackendClient {
    cmd_tx: mpsc::UnboundedSender<BackendCommand>,
    event_rx: async_channel::Receiver<BackendEvent>,
}

impl BackendClient for TokioBackendClient {
    fn send(&self, cmd: BackendCommand) -> Result<(), BackendError> {
        self.cmd_tx
            .send(cmd)
            .map_err(|_| BackendError::ChannelClosed)
    }

    fn events(&self) -> async_channel::Receiver<BackendEvent> {
        self.event_rx.clone()
    }
}

/// Owns the background Tokio runtime, shutdown signal, and IPC socket guard.
///
/// Keep this value alive in `main()` until GPUI exits so all background services
/// shut down cleanly and the IPC socket is removed on drop.
pub struct BackendHandle {
    _runtime: Runtime,
    _socket_guard: Option<SocketGuard>,
    shutdown_tx: watch::Sender<bool>,
}

impl Drop for BackendHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}

impl BackendHandle {
    /// Starts the 2-thread Tokio runtime, IPC listener, and all backend service workers.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::RuntimeInit`] if the Tokio runtime cannot be created.
    #[expect(
        clippy::too_many_lines,
        reason = "wires Tokio runtime, IPC listener, workers, and command router in one cohesive startup function"
    )]
    pub fn start() -> Result<(Self, Arc<TokioBackendClient>), BackendError> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("hyprcontrol-bg")
            .enable_all()
            .build()
            .map_err(BackendError::RuntimeInit)?;

        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<BackendCommand>();
        let (event_tx, event_rx) = async_channel::unbounded::<BackendEvent>();
        let (wifi_tx, wifi_rx) = mpsc::unbounded_channel::<WifiCommand>();
        let (bt_tx, bt_rx) = mpsc::unbounded_channel::<BluetoothCommand>();
        let (bat_tx, bat_rx) = mpsc::unbounded_channel::<BatteryCommand>();
        let (audio_tx, audio_rx) = mpsc::unbounded_channel::<AudioCommand>();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let socket_guard = {
            let _enter = runtime.enter();
            match bind_ipc_listener(&socket_path()) {
                Ok((listener, guard)) => {
                    let ipc_tx = event_tx.clone();
                    runtime.spawn(run_ipc_server(listener, ipc_tx));
                    Some(guard)
                }
                Err(err) => {
                    tracing::warn!(error = %err, "single-instance IPC socket disabled");
                    None
                }
            }
        };

        let bt_audio_profiles = Arc::new(PipeWireAudioProfileProvider::new(audio_tx.clone()));
        runtime.spawn(run_audio_worker(
            audio_rx,
            event_tx.clone(),
            shutdown_rx.clone(),
        ));
        runtime.spawn(run_wifi_worker(wifi_rx, event_tx.clone()));
        runtime.spawn(run_bluetooth_worker(
            bt_audio_profiles,
            bt_rx,
            event_tx.clone(),
            shutdown_rx,
        ));
        runtime.spawn(run_battery_worker(bat_rx, event_tx));

        runtime.spawn(async move {
            while let Some(cmd) = cmd_rx.recv().await {
                match cmd {
                    BackendCommand::WifiScan => {
                        let _ = wifi_tx.send(WifiCommand::Scan);
                    }
                    BackendCommand::WifiSetEnabled(enabled) => {
                        let _ = wifi_tx.send(WifiCommand::SetEnabled(enabled));
                    }
                    BackendCommand::WifiConnect {
                        ssid,
                        interface,
                        password,
                    } => {
                        let _ = wifi_tx.send(WifiCommand::Connect {
                            ssid,
                            interface,
                            password,
                        });
                    }
                    BackendCommand::WifiDisconnect { interface } => {
                        let _ = wifi_tx.send(WifiCommand::Disconnect { interface });
                    }
                    BackendCommand::WifiForget { ssid } => {
                        let _ = wifi_tx.send(WifiCommand::Forget { ssid });
                    }
                    BackendCommand::BtSetPowered(powered) => {
                        let _ = bt_tx.send(BluetoothCommand::SetPowered(powered));
                    }
                    BackendCommand::BtSetDiscoverable(discoverable) => {
                        let _ = bt_tx.send(BluetoothCommand::SetDiscoverable(discoverable));
                    }
                    BackendCommand::BtSetScanning(scanning) => {
                        let _ = bt_tx.send(BluetoothCommand::SetScanning(scanning));
                    }
                    BackendCommand::BtConnect(addr) => {
                        let _ = bt_tx.send(BluetoothCommand::Connect(addr));
                    }
                    BackendCommand::BtDisconnect(addr) => {
                        let _ = bt_tx.send(BluetoothCommand::Disconnect(addr));
                    }
                    BackendCommand::BtPairAndConnect(addr) => {
                        let _ = bt_tx.send(BluetoothCommand::PairAndConnect(addr));
                    }
                    BackendCommand::BtRemove(addr) => {
                        let _ = bt_tx.send(BluetoothCommand::Remove(addr));
                    }
                    BackendCommand::BtPairingReply { id, decision } => {
                        let _ = bt_tx.send(BluetoothCommand::PairingReply { id, decision });
                    }
                    BackendCommand::BtRefresh => {
                        let _ = bt_tx.send(BluetoothCommand::Refresh);
                    }
                    BackendCommand::BtSetAudioProfile {
                        address,
                        profile_index,
                    } => {
                        let _ = bt_tx.send(BluetoothCommand::SetAudioProfile {
                            address,
                            profile_index,
                        });
                    }
                    BackendCommand::BatteryRefresh => {
                        let _ = bat_tx.send(BatteryCommand::Refresh);
                    }
                    BackendCommand::PowerProfileSet(profile) => {
                        let _ = bat_tx.send(BatteryCommand::SetProfile(profile));
                    }
                    BackendCommand::AudioRefresh => {
                        let _ = audio_tx.send(AudioCommand::Refresh);
                    }
                    BackendCommand::AudioSetMeterScope(scope) => {
                        let _ = audio_tx.send(AudioCommand::SetMeterScope(scope));
                    }
                    BackendCommand::AudioSetSinkVolume { id, volume_percent } => {
                        let _ = audio_tx.send(AudioCommand::SetSinkVolume { id, volume_percent });
                    }
                    BackendCommand::AudioSetSinkMute { id, muted } => {
                        let _ = audio_tx.send(AudioCommand::SetSinkMute { id, muted });
                    }
                    BackendCommand::AudioSetDefaultSink(name) => {
                        let _ = audio_tx.send(AudioCommand::SetDefaultSink(name));
                    }
                    BackendCommand::AudioSetSourceVolume { id, volume_percent } => {
                        let _ = audio_tx.send(AudioCommand::SetSourceVolume { id, volume_percent });
                    }
                    BackendCommand::AudioSetSourceMute { id, muted } => {
                        let _ = audio_tx.send(AudioCommand::SetSourceMute { id, muted });
                    }
                    BackendCommand::AudioSetDefaultSource(name) => {
                        let _ = audio_tx.send(AudioCommand::SetDefaultSource(name));
                    }
                    BackendCommand::AudioSetPlaybackStreamVolume { id, volume_percent } => {
                        let _ = audio_tx
                            .send(AudioCommand::SetPlaybackStreamVolume { id, volume_percent });
                    }
                    BackendCommand::AudioSetPlaybackStreamMute { id, muted } => {
                        let _ = audio_tx.send(AudioCommand::SetPlaybackStreamMute { id, muted });
                    }
                    BackendCommand::AudioMovePlaybackStream {
                        stream_id,
                        sink_serial,
                    } => {
                        let _ = audio_tx.send(AudioCommand::MovePlaybackStream {
                            stream_id,
                            sink_serial,
                        });
                    }
                    BackendCommand::AudioSetRecordingStreamVolume { id, volume_percent } => {
                        let _ = audio_tx
                            .send(AudioCommand::SetRecordingStreamVolume { id, volume_percent });
                    }
                    BackendCommand::AudioSetRecordingStreamMute { id, muted } => {
                        let _ = audio_tx.send(AudioCommand::SetRecordingStreamMute { id, muted });
                    }
                    BackendCommand::AudioMoveRecordingStream {
                        stream_id,
                        source_serial,
                    } => {
                        let _ = audio_tx.send(AudioCommand::MoveRecordingStream {
                            stream_id,
                            source_serial,
                        });
                    }
                    BackendCommand::AudioSetCardProfile {
                        device_id,
                        profile_index,
                    } => {
                        let _ = audio_tx.send(AudioCommand::SetCardProfile {
                            device_id,
                            profile_index,
                        });
                    }
                }
            }
        });

        let client = Arc::new(TokioBackendClient { cmd_tx, event_rx });
        Ok((
            Self {
                _runtime: runtime,
                _socket_guard: socket_guard,
                shutdown_tx,
            },
            client,
        ))
    }
}
