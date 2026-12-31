//! Native `PipeWire` audio backend (`pipewire 0.10` / `libpipewire-0.3`).
//!
//! Runs a dedicated OS thread hosting a `MainLoopBox` that tracks `Metadata`,
//! `Device`, `Node`, and `Link` globals, serves Bluetooth audio profile queries
//! and switches for [`BluetoothService`](crate::backend::bluetooth::BluetoothService),
//! and attaches scoped passive `StreamBox` capture meters strictly for the
//! currently visible Audio sub-tab.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use pipewire::context::ContextRc;
use pipewire::core::CoreRc;
use pipewire::device::{Device, DeviceListener};
use pipewire::main_loop::MainLoopRc;
use pipewire::metadata::{Metadata, MetadataListener};
use pipewire::node::{Node, NodeListener, NodeState};
use pipewire::properties::properties;
use pipewire::registry::{GlobalObject, RegistryRc};
use pipewire::spa::param::ParamType;
use pipewire::spa::pod::deserialize::PodDeserializer;
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::pod::{Object, Pod, Property, Value, ValueArray};
use pipewire::spa::sys;
use pipewire::spa::utils::dict::DictRef;
use pipewire::spa::utils::{Direction, SpaTypes};
use pipewire::stream::{StreamFlags, StreamListener, StreamRc};
use pipewire::types::ObjectType;
use tokio::sync::{mpsc, oneshot, watch};

use crate::backend::traits::{
    AudioAdapter, AudioError, BackendError, BluetoothAudioProfileProvider,
};
use crate::models::{
    AudioCardItem, AudioDeviceItem, AudioLevels, AudioMeterKey, AudioMeterScope, AudioSnapshot,
    AudioStreamItem, BackendEvent, BluetoothAudioProfile, BluetoothAudioState, decay_peak_level,
    is_internal_audio_stream, parse_bluez_card_mac, parse_default_metadata_node_name,
    percent_to_pipewire_linear, pipewire_linear_to_percent, sort_audio_cards, sort_audio_devices,
    sort_audio_streams, sort_bluetooth_audio_profiles,
};

/// Debounce window coalescing bursts of `PipeWire` registry/param events.
const SNAPSHOT_DEBOUNCE: Duration = Duration::from_millis(40);

/// Level-meter flush cadence (~30 FPS) active only while on the Audio tab.
const LEVEL_TICK_INTERVAL: Duration = Duration::from_millis(33);

/// Epsilon below which smoothed peak updates are suppressed to avoid idle repaints.
const LEVEL_EPSILON: f32 = 0.001;

/// Timeout for Bluetooth audio profile roundtrips over the `PipeWire` command channel.
const BT_PROFILE_RPC_TIMEOUT: Duration = Duration::from_secs(3);

/// Backoff delay before retrying a failed `PipeWire` daemon connection.
const RECONNECT_DELAY: Duration = Duration::from_secs(2);

/// Commands accepted by the native `PipeWire` worker thread.
#[derive(Debug)]
pub enum AudioCommand {
    /// Force an immediate snapshot emission.
    Refresh,
    /// Update which nodes have passive peak meter capture streams attached.
    SetMeterScope(AudioMeterScope),
    /// Set volume (`0..=150%`) for an output device (`Audio/Sink`).
    SetSinkVolume {
        /// Target sink node ID.
        id: u32,
        /// Volume percentage (`0..=150`).
        volume_percent: u16,
    },
    /// Set mute state for an output device (`Audio/Sink`).
    SetSinkMute {
        /// Target sink node ID.
        id: u32,
        /// Whether the sink should be muted.
        muted: bool,
    },
    /// Set the system default output device by `node.name`.
    SetDefaultSink(String),
    /// Set volume (`0..=150%`) for an input device (`Audio/Source`).
    SetSourceVolume {
        /// Target source node ID.
        id: u32,
        /// Volume percentage (`0..=150`).
        volume_percent: u16,
    },
    /// Set mute state for an input device (`Audio/Source`).
    SetSourceMute {
        /// Target source node ID.
        id: u32,
        /// Whether the source should be muted.
        muted: bool,
    },
    /// Set the system default input device by `node.name`.
    SetDefaultSource(String),
    /// Set volume (`0..=150%`) for a playback application stream.
    SetPlaybackStreamVolume {
        /// Target playback stream node ID.
        id: u32,
        /// Volume percentage (`0..=150`).
        volume_percent: u16,
    },
    /// Set mute state for a playback application stream.
    SetPlaybackStreamMute {
        /// Target playback stream node ID.
        id: u32,
        /// Whether the stream should be muted.
        muted: bool,
    },
    /// Route a playback stream to a sink by `object.serial`.
    MovePlaybackStream {
        /// Target playback stream node ID.
        stream_id: u32,
        /// Destination sink `object.serial`.
        sink_serial: u64,
    },
    /// Set volume (`0..=150%`) for a recording application stream.
    SetRecordingStreamVolume {
        /// Target recording stream node ID.
        id: u32,
        /// Volume percentage (`0..=150`).
        volume_percent: u16,
    },
    /// Set mute state for a recording application stream.
    SetRecordingStreamMute {
        /// Target recording stream node ID.
        id: u32,
        /// Whether the stream should be muted.
        muted: bool,
    },
    /// Route a recording stream to a source by `object.serial`.
    MoveRecordingStream {
        /// Target recording stream node ID.
        stream_id: u32,
        /// Destination source `object.serial`.
        source_serial: u64,
    },
    /// Switch the active `PipeWire` profile for an audio card (`PipeWire:Interface:Device`).
    SetCardProfile {
        /// `PipeWire` device global ID.
        device_id: u32,
        /// Target `PipeWire` profile index.
        profile_index: u32,
    },
    /// Query current `PipeWire` Bluetooth audio profiles keyed by uppercase MAC address.
    ListBluetoothProfiles(
        oneshot::Sender<Result<HashMap<String, BluetoothAudioState>, BackendError>>,
    ),
    /// Switch the active `PipeWire` profile for a Bluetooth card device.
    SetBluetoothDeviceProfile {
        /// `PipeWire` device global ID.
        device_id: u32,
        /// Target `PipeWire` profile index.
        profile_index: u32,
        /// Reply sender notified once the parameter update is dispatched.
        reply: oneshot::Sender<Result<(), BackendError>>,
    },
    /// Terminate the `PipeWire` main loop and exit the worker thread.
    Shutdown,
}

// ---------------------------------------------------------------------------
// Bluetooth Audio Profile Provider (shared native PipeWire worker)
// ---------------------------------------------------------------------------

/// [`BluetoothAudioProfileProvider`] backed directly by the shared native `PipeWire` worker.
#[derive(Clone)]
pub struct PipeWireAudioProfileProvider {
    cmd_tx: mpsc::UnboundedSender<AudioCommand>,
}

impl PipeWireAudioProfileProvider {
    /// Creates a new provider dispatching profile requests to `cmd_tx`.
    #[must_use]
    pub fn new(cmd_tx: mpsc::UnboundedSender<AudioCommand>) -> Self {
        Self { cmd_tx }
    }
}

impl BluetoothAudioProfileProvider for PipeWireAudioProfileProvider {
    async fn list_device_profiles(
        &self,
    ) -> Result<HashMap<String, BluetoothAudioState>, BackendError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(AudioCommand::ListBluetoothProfiles(reply_tx))
            .map_err(|_| AudioError::Unavailable("PipeWire worker closed".to_owned()))?;
        tokio::time::timeout(BT_PROFILE_RPC_TIMEOUT, reply_rx)
            .await
            .map_err(|_| AudioError::Operation("PipeWire profile query timed out".to_owned()))?
            .map_err(|_| AudioError::Unavailable("PipeWire worker dropped reply".to_owned()))?
    }

    async fn set_profile(&self, device_id: u32, profile_index: u32) -> Result<(), BackendError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(AudioCommand::SetBluetoothDeviceProfile {
                device_id,
                profile_index,
                reply: reply_tx,
            })
            .map_err(|_| AudioError::Unavailable("PipeWire worker closed".to_owned()))?;
        let res = tokio::time::timeout(BT_PROFILE_RPC_TIMEOUT, reply_rx)
            .await
            .map_err(|_| AudioError::Operation("PipeWire set-profile timed out".to_owned()))?
            .map_err(|_| AudioError::Unavailable("PipeWire worker dropped reply".to_owned()))?;
        res?;
        tokio::time::sleep(Duration::from_millis(120)).await;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Testable Audio Service Orchestrator
// ---------------------------------------------------------------------------

/// Orchestrator dispatching [`AudioCommand`] values against an [`AudioAdapter`].
pub struct AudioService<A: AudioAdapter> {
    adapter: Arc<A>,
    event_tx: async_channel::Sender<BackendEvent>,
    last_snapshot: AudioSnapshot,
}

impl<A: AudioAdapter> AudioService<A> {
    /// Creates a new [`AudioService`].
    #[must_use]
    pub fn new(adapter: Arc<A>, event_tx: async_channel::Sender<BackendEvent>) -> Self {
        Self {
            adapter,
            event_tx,
            last_snapshot: AudioSnapshot::default(),
        }
    }

    /// Reads a fresh snapshot from the adapter and pushes [`BackendEvent::AudioUpdated`].
    pub async fn refresh(&mut self, error_override: Option<String>) {
        match self.adapter.snapshot().await {
            Ok(mut snap) => {
                snap.error = error_override;
                self.last_snapshot = snap.clone();
                let _ = self
                    .event_tx
                    .send(BackendEvent::AudioUpdated(Box::new(snap)))
                    .await;
            }
            Err(err) => {
                self.last_snapshot.available = false;
                self.last_snapshot.error = Some(error_override.unwrap_or_else(|| err.to_string()));
                let _ = self
                    .event_tx
                    .send(BackendEvent::AudioUpdated(Box::new(
                        self.last_snapshot.clone(),
                    )))
                    .await;
            }
        }
    }

    /// Executes a single [`AudioCommand`] and publishes the updated snapshot.
    pub async fn handle_command(&mut self, cmd: AudioCommand) {
        let error = match cmd {
            AudioCommand::Refresh => None,
            AudioCommand::SetMeterScope(scope) => self.adapter.set_meter_scope(scope).await.err(),
            AudioCommand::SetSinkVolume { id, volume_percent } => {
                self.adapter.set_sink_volume(id, volume_percent).await.err()
            }
            AudioCommand::SetSinkMute { id, muted } => {
                self.adapter.set_sink_mute(id, muted).await.err()
            }
            AudioCommand::SetDefaultSink(name) => self.adapter.set_default_sink(&name).await.err(),
            AudioCommand::SetSourceVolume { id, volume_percent } => self
                .adapter
                .set_source_volume(id, volume_percent)
                .await
                .err(),
            AudioCommand::SetSourceMute { id, muted } => {
                self.adapter.set_source_mute(id, muted).await.err()
            }
            AudioCommand::SetDefaultSource(name) => {
                self.adapter.set_default_source(&name).await.err()
            }
            AudioCommand::SetPlaybackStreamVolume { id, volume_percent } => self
                .adapter
                .set_playback_stream_volume(id, volume_percent)
                .await
                .err(),
            AudioCommand::SetPlaybackStreamMute { id, muted } => {
                self.adapter.set_playback_stream_mute(id, muted).await.err()
            }
            AudioCommand::MovePlaybackStream {
                stream_id,
                sink_serial,
            } => self
                .adapter
                .move_playback_stream(stream_id, sink_serial)
                .await
                .err(),
            AudioCommand::SetRecordingStreamVolume { id, volume_percent } => self
                .adapter
                .set_recording_stream_volume(id, volume_percent)
                .await
                .err(),
            AudioCommand::SetRecordingStreamMute { id, muted } => self
                .adapter
                .set_recording_stream_mute(id, muted)
                .await
                .err(),
            AudioCommand::MoveRecordingStream {
                stream_id,
                source_serial,
            } => self
                .adapter
                .move_recording_stream(stream_id, source_serial)
                .await
                .err(),
            AudioCommand::SetCardProfile {
                device_id,
                profile_index,
            } => self
                .adapter
                .set_card_profile(device_id, profile_index)
                .await
                .err(),
            AudioCommand::ListBluetoothProfiles(_)
            | AudioCommand::SetBluetoothDeviceProfile { .. }
            | AudioCommand::Shutdown => return,
        };
        self.refresh(error.map(|e| e.to_string())).await;
    }
}

// ---------------------------------------------------------------------------
// Production PipeWire Worker Thread
// ---------------------------------------------------------------------------

/// Spawns the dedicated native `PipeWire` OS thread and bridges Tokio commands to it.
pub async fn run_audio_worker(
    mut cmd_rx: mpsc::UnboundedReceiver<AudioCommand>,
    event_tx: async_channel::Sender<BackendEvent>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let (pw_tx, pw_rx) = pipewire::channel::channel::<AudioCommand>();
    let thread_events = event_tx.clone();
    let pw_thread = thread::Builder::new()
        .name("hyprcontrol-pw".to_owned())
        .spawn(move || run_pipewire_thread(pw_rx, &thread_events));

    if let Err(err) = pw_thread {
        let snap = AudioSnapshot {
            available: false,
            error: Some(format!("failed to spawn PipeWire thread: {err}")),
            ..AudioSnapshot::default()
        };
        let _ = event_tx
            .send(BackendEvent::AudioUpdated(Box::new(snap)))
            .await;
        return;
    }

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else {
                    let _ = pw_tx.send(AudioCommand::Shutdown);
                    break;
                };
                if pw_tx.send(cmd).is_err() {
                    break;
                }
            }
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    let _ = pw_tx.send(AudioCommand::Shutdown);
                    break;
                }
            }
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum NodeKind {
    Sink,
    Source,
    PlaybackStream,
    RecordingStream,
}

impl NodeKind {
    fn from_media_class(media_class: &str) -> Option<Self> {
        match media_class {
            "Audio/Sink" => Some(Self::Sink),
            "Audio/Source" => Some(Self::Source),
            "Stream/Output/Audio" => Some(Self::PlaybackStream),
            "Stream/Input/Audio" => Some(Self::RecordingStream),
            _ => None,
        }
    }

    const fn is_device(self) -> bool {
        matches!(self, Self::Sink | Self::Source)
    }
}

#[derive(Clone, Debug, Default)]
struct RouteInfo {
    index: i32,
    device: i32,
    direction: u32,
    description: Option<String>,
    volume_percent: u16,
    channel_count: u8,
    muted: bool,
}

#[derive(Clone, Debug, Default)]
struct ProfileInfo {
    index: u32,
    description: String,
    available: bool,
    priority: u32,
}

struct DeviceEntry {
    proxy: Device,
    _listener: DeviceListener,
    id: u32,
    device_name: String,
    description: String,
    routes: HashMap<i32, RouteInfo>,
    profiles: HashMap<u32, ProfileInfo>,
    active_profile_index: Option<u32>,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "models independent boolean properties reported directly by PipeWire"
)]
struct NodeEntry {
    proxy: Node,
    _listener: NodeListener,
    id: u32,
    serial: u64,
    kind: NodeKind,
    name: String,
    description: String,
    app_name: String,
    app_id: Option<String>,
    media_name: Option<String>,
    is_passive: bool,
    has_app_name: bool,
    device_id: Option<u32>,
    card_profile_device: Option<i32>,
    volume_percent: u16,
    channel_count: u8,
    muted: bool,
    paused: bool,
}

#[derive(Copy, Clone, Debug)]
struct LinkEntry {
    output_node_id: u32,
    input_node_id: u32,
}

struct ActiveMeter {
    _stream: StreamRc,
    _listener: StreamListener<Arc<AtomicU32>>,
    target_serial: u64,
    capture_sink: bool,
    peak: Arc<AtomicU32>,
}

struct PipeWireGraph {
    event_tx: async_channel::Sender<BackendEvent>,
    default_metadata: Option<Metadata>,
    default_metadata_listener: Option<MetadataListener>,
    default_metadata_id: Option<u32>,
    default_sink_name: Option<String>,
    default_source_name: Option<String>,
    target_objects: HashMap<u32, String>,
    devices: HashMap<u32, DeviceEntry>,
    nodes: HashMap<u32, NodeEntry>,
    links: HashMap<u32, LinkEntry>,
    meter_scope: AudioMeterScope,
    meters: HashMap<u32, ActiveMeter>,
    smoothed_peaks: HashMap<AudioMeterKey, f32>,
    snapshot_dirty: bool,
}

impl PipeWireGraph {
    fn new(event_tx: async_channel::Sender<BackendEvent>) -> Self {
        Self {
            event_tx,
            default_metadata: None,
            default_metadata_listener: None,
            default_metadata_id: None,
            default_sink_name: None,
            default_source_name: None,
            target_objects: HashMap::new(),
            devices: HashMap::new(),
            nodes: HashMap::new(),
            links: HashMap::new(),
            meter_scope: AudioMeterScope::None,
            meters: HashMap::new(),
            smoothed_peaks: HashMap::new(),
            snapshot_dirty: true,
        }
    }

    fn route_for_node(&self, node: &NodeEntry) -> Option<&RouteInfo> {
        let dev_id = node.device_id?;
        let card_dev = node.card_profile_device?;
        let device = self.devices.get(&dev_id)?;
        let expected_dir = match node.kind {
            NodeKind::Sink => sys::SPA_DIRECTION_OUTPUT,
            NodeKind::Source => sys::SPA_DIRECTION_INPUT,
            NodeKind::PlaybackStream | NodeKind::RecordingStream => return None,
        };
        device
            .routes
            .values()
            .find(|r| r.device == card_dev && r.direction == expected_dir)
    }

    fn resolve_stream_target_id(&self, stream: &NodeEntry) -> Option<u32> {
        match stream.kind {
            NodeKind::PlaybackStream => {
                if let Some(link) = self.links.values().find(|l| {
                    l.output_node_id == stream.id && self.nodes.contains_key(&l.input_node_id)
                }) {
                    return Some(link.input_node_id);
                }
                if let Some(target) = self.target_objects.get(&stream.id) {
                    return self.find_node_id_by_target(NodeKind::Sink, target);
                }
                self.default_sink_name.as_deref().and_then(|name| {
                    self.nodes
                        .values()
                        .find(|n| n.kind == NodeKind::Sink && n.name == name)
                        .map(|n| n.id)
                })
            }
            NodeKind::RecordingStream => {
                if let Some(link) = self.links.values().find(|l| {
                    l.input_node_id == stream.id && self.nodes.contains_key(&l.output_node_id)
                }) {
                    return Some(link.output_node_id);
                }
                if let Some(target) = self.target_objects.get(&stream.id) {
                    return self.find_node_id_by_target(NodeKind::Source, target);
                }
                self.default_source_name.as_deref().and_then(|name| {
                    self.nodes
                        .values()
                        .find(|n| n.kind == NodeKind::Source && n.name == name)
                        .map(|n| n.id)
                })
            }
            NodeKind::Sink | NodeKind::Source => None,
        }
    }

    fn find_node_id_by_target(&self, kind: NodeKind, target: &str) -> Option<u32> {
        let trimmed = target.trim();
        if let Ok(serial) = trimmed.parse::<u64>()
            && let Some(node) = self
                .nodes
                .values()
                .find(|n| n.kind == kind && n.serial == serial)
        {
            return Some(node.id);
        }
        self.nodes
            .values()
            .find(|n| n.kind == kind && n.name == trimmed)
            .map(|n| n.id)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "assembles sinks, sources, playback/recording streams, and card profiles into one atomic snapshot"
    )]
    fn build_snapshot(&self) -> AudioSnapshot {
        let mut output_devices = Vec::new();
        let mut input_devices = Vec::new();
        let mut playback_streams = Vec::new();
        let mut recording_streams = Vec::new();

        for node in self.nodes.values() {
            match node.kind {
                NodeKind::Sink | NodeKind::Source => {
                    let route = self.route_for_node(node);
                    let (volume_percent, channel_count, muted, active_route) =
                        if let Some(r) = route {
                            (
                                r.volume_percent,
                                r.channel_count.max(1),
                                r.muted,
                                r.description.clone(),
                            )
                        } else {
                            (
                                node.volume_percent,
                                node.channel_count.max(1),
                                node.muted,
                                None,
                            )
                        };
                    let is_default = match node.kind {
                        NodeKind::Sink => {
                            self.default_sink_name.as_deref() == Some(node.name.as_str())
                        }
                        NodeKind::Source => {
                            self.default_source_name.as_deref() == Some(node.name.as_str())
                        }
                        _ => false,
                    };
                    let item = AudioDeviceItem {
                        id: node.id,
                        serial: node.serial,
                        name: node.name.clone(),
                        description: node.description.clone(),
                        active_route,
                        volume_percent,
                        channel_count,
                        muted,
                        is_default,
                        card_id: node.device_id,
                    };
                    if node.kind == NodeKind::Sink {
                        output_devices.push(item);
                    } else {
                        input_devices.push(item);
                    }
                }
                NodeKind::PlaybackStream | NodeKind::RecordingStream => {
                    if is_internal_audio_stream(
                        node.app_id.as_deref(),
                        Some(&node.name),
                        node.is_passive,
                        node.has_app_name,
                    ) {
                        continue;
                    }
                    let device_id = self.resolve_stream_target_id(node);
                    let item = AudioStreamItem {
                        id: node.id,
                        serial: node.serial,
                        app_name: node.app_name.clone(),
                        media_name: node.media_name.clone(),
                        device_id,
                        volume_percent: node.volume_percent,
                        channel_count: node.channel_count.max(1),
                        muted: node.muted,
                        paused: node.paused,
                    };
                    if node.kind == NodeKind::PlaybackStream {
                        playback_streams.push(item);
                    } else {
                        recording_streams.push(item);
                    }
                }
            }
        }

        let mut cards: Vec<AudioCardItem> = self
            .devices
            .values()
            .filter(|device| !device.profiles.is_empty())
            .map(|device| {
                let mut profiles: Vec<BluetoothAudioProfile> = device
                    .profiles
                    .values()
                    .map(|p| BluetoothAudioProfile {
                        index: p.index,
                        description: p.description.clone(),
                        active: device.active_profile_index == Some(p.index),
                        available: p.available,
                        priority: p.priority,
                    })
                    .collect();
                sort_bluetooth_audio_profiles(&mut profiles);
                AudioCardItem {
                    id: device.id,
                    name: device.device_name.clone(),
                    description: device.description.clone(),
                    profiles,
                }
            })
            .collect();

        sort_audio_devices(&mut output_devices);
        sort_audio_devices(&mut input_devices);
        sort_audio_streams(&mut playback_streams);
        sort_audio_streams(&mut recording_streams);
        sort_audio_cards(&mut cards);

        AudioSnapshot {
            available: true,
            playback_streams,
            recording_streams,
            output_devices,
            input_devices,
            cards,
            error: None,
        }
    }

    fn emit_snapshot(&mut self) {
        self.snapshot_dirty = false;
        let snap = self.build_snapshot();
        let _ = self
            .event_tx
            .try_send(BackendEvent::AudioUpdated(Box::new(snap)));
    }

    fn list_bluetooth_profiles(&self) -> HashMap<String, BluetoothAudioState> {
        let mut by_mac = HashMap::new();
        for device in self.devices.values() {
            let Some(mac) = parse_bluez_card_mac(&device.device_name) else {
                continue;
            };
            if device.profiles.is_empty() {
                continue;
            }
            let mut profiles: Vec<BluetoothAudioProfile> = device
                .profiles
                .values()
                .map(|p| BluetoothAudioProfile {
                    index: p.index,
                    description: p.description.clone(),
                    active: device.active_profile_index == Some(p.index),
                    available: p.available,
                    priority: p.priority,
                })
                .collect();
            sort_bluetooth_audio_profiles(&mut profiles);
            by_mac.insert(
                mac,
                BluetoothAudioState {
                    device_id: device.id,
                    profiles,
                },
            );
        }
        by_mac
    }

    fn set_node_volume(&self, node_id: u32, volume_percent: u16) {
        let Some(node) = self.nodes.get(&node_id) else {
            return;
        };
        let clamped = volume_percent.min(crate::models::AUDIO_MAX_VOLUME_PERCENT);
        let linear = percent_to_pipewire_linear(clamped);

        if node.kind.is_device()
            && let Some(route) = self.route_for_node(node)
            && let Some(device) = self.devices.get(&node.device_id.unwrap_or(0))
            && let Some(bytes) = build_route_volume_pod(
                route.index,
                route.device,
                usize::from(route.channel_count.max(1)),
                linear,
            )
            && let Some(pod) = Pod::from_bytes(&bytes)
        {
            device.proxy.set_param(ParamType::Route, 0, pod);
            return;
        }

        if let Some(bytes) = build_props_volume_pod(usize::from(node.channel_count.max(1)), linear)
            && let Some(pod) = Pod::from_bytes(&bytes)
        {
            node.proxy.set_param(ParamType::Props, 0, pod);
        }
    }

    fn set_node_mute(&self, node_id: u32, muted: bool) {
        let Some(node) = self.nodes.get(&node_id) else {
            return;
        };

        if node.kind.is_device()
            && let Some(route) = self.route_for_node(node)
            && let Some(device) = self.devices.get(&node.device_id.unwrap_or(0))
            && let Some(bytes) = build_route_mute_pod(route.index, route.device, muted)
            && let Some(pod) = Pod::from_bytes(&bytes)
        {
            device.proxy.set_param(ParamType::Route, 0, pod);
            return;
        }

        if let Some(bytes) = build_props_mute_pod(muted)
            && let Some(pod) = Pod::from_bytes(&bytes)
        {
            node.proxy.set_param(ParamType::Props, 0, pod);
        }
    }

    fn set_default_node(&self, key: &str, name: &str) {
        let Some(metadata) = &self.default_metadata else {
            return;
        };
        let value = serde_json::json!({ "name": name }).to_string();
        metadata.set_property(0, key, Some("Spa:String:JSON"), Some(&value));
    }

    fn move_stream(&self, stream_id: u32, target_serial: u64) {
        let Some(metadata) = &self.default_metadata else {
            return;
        };
        let serial_str = target_serial.to_string();
        metadata.set_property(
            stream_id,
            "target.object",
            Some("Spa:Id"),
            Some(&serial_str),
        );
    }

    fn desired_meters(&self) -> HashMap<u32, (u64, bool)> {
        let mut desired = HashMap::new();
        match self.meter_scope {
            AudioMeterScope::None => {}
            AudioMeterScope::Output => {
                for node in self.nodes.values() {
                    if node.kind == NodeKind::Sink && node.serial > 0 {
                        desired.insert(node.id, (node.serial, true));
                    }
                }
            }
            AudioMeterScope::Input => {
                for node in self.nodes.values() {
                    if node.kind == NodeKind::Source && node.serial > 0 {
                        desired.insert(node.id, (node.serial, false));
                    }
                }
            }
            AudioMeterScope::Playback => {
                for node in self.nodes.values() {
                    if node.kind == NodeKind::PlaybackStream
                        && !node.paused
                        && node.serial > 0
                        && !is_internal_audio_stream(
                            node.app_id.as_deref(),
                            Some(&node.name),
                            node.is_passive,
                            node.has_app_name,
                        )
                    {
                        desired.insert(node.id, (node.serial, true));
                    }
                }
            }
            AudioMeterScope::Recording => {
                let mut source_ids = HashSet::new();
                for node in self.nodes.values() {
                    if node.kind == NodeKind::RecordingStream
                        && !node.paused
                        && !is_internal_audio_stream(
                            node.app_id.as_deref(),
                            Some(&node.name),
                            node.is_passive,
                            node.has_app_name,
                        )
                        && let Some(src_id) = self.resolve_stream_target_id(node)
                    {
                        source_ids.insert(src_id);
                    }
                }
                for src_id in source_ids {
                    if let Some(src) = self.nodes.get(&src_id)
                        && src.serial > 0
                    {
                        desired.insert(src.id, (src.serial, false));
                    }
                }
            }
        }
        desired
    }

    fn reconcile_meters(&mut self, core: &CoreRc) {
        let desired = self.desired_meters();
        self.meters.retain(|node_id, meter| {
            desired.get(node_id).is_some_and(|(serial, cap_sink)| {
                *serial == meter.target_serial && *cap_sink == meter.capture_sink
            })
        });

        for (node_id, (target_serial, capture_sink)) in desired {
            if self.meters.contains_key(&node_id) {
                continue;
            }
            if let Some(meter) = create_peak_meter(core, target_serial, capture_sink) {
                self.meters.insert(node_id, meter);
            }
        }

        if self.meter_scope == AudioMeterScope::None {
            self.smoothed_peaks.clear();
        }
    }

    fn flush_levels(&mut self) {
        if self.meter_scope == AudioMeterScope::None {
            return;
        }

        let mut incoming: HashMap<AudioMeterKey, f32> = HashMap::new();
        match self.meter_scope {
            AudioMeterScope::None => return,
            AudioMeterScope::Output => {
                for (id, meter) in &self.meters {
                    let bits = meter.peak.swap(0.0_f32.to_bits(), Ordering::AcqRel);
                    incoming.insert(AudioMeterKey::Sink(*id), f32::from_bits(bits));
                }
            }
            AudioMeterScope::Input => {
                for (id, meter) in &self.meters {
                    let bits = meter.peak.swap(0.0_f32.to_bits(), Ordering::AcqRel);
                    incoming.insert(AudioMeterKey::Source(*id), f32::from_bits(bits));
                }
            }
            AudioMeterScope::Playback => {
                for (id, meter) in &self.meters {
                    let bits = meter.peak.swap(0.0_f32.to_bits(), Ordering::AcqRel);
                    incoming.insert(AudioMeterKey::PlaybackStream(*id), f32::from_bits(bits));
                }
            }
            AudioMeterScope::Recording => {
                let mut src_peaks = HashMap::new();
                for (src_id, meter) in &self.meters {
                    let bits = meter.peak.swap(0.0_f32.to_bits(), Ordering::AcqRel);
                    src_peaks.insert(*src_id, f32::from_bits(bits));
                }
                for node in self.nodes.values() {
                    if node.kind == NodeKind::RecordingStream
                        && !node.paused
                        && !is_internal_audio_stream(
                            node.app_id.as_deref(),
                            Some(&node.name),
                            node.is_passive,
                            node.has_app_name,
                        )
                    {
                        let peak = self
                            .resolve_stream_target_id(node)
                            .and_then(|src_id| src_peaks.get(&src_id).copied())
                            .unwrap_or(0.0);
                        incoming.insert(AudioMeterKey::RecordingStream(node.id), peak);
                    }
                }
            }
        }

        let mut next = HashMap::with_capacity(incoming.len());
        let mut changed = incoming.len() != self.smoothed_peaks.len();
        for (key, raw) in incoming {
            let prev = self.smoothed_peaks.get(&key).copied().unwrap_or(0.0);
            let smoothed = decay_peak_level(prev, raw);
            if (smoothed - prev).abs() > LEVEL_EPSILON || !self.smoothed_peaks.contains_key(&key) {
                changed = true;
            }
            next.insert(key, smoothed);
        }

        self.smoothed_peaks.clone_from(&next);
        if changed {
            let _ = self
                .event_tx
                .try_send(BackendEvent::AudioLevelsUpdated(Box::new(AudioLevels {
                    peaks: next,
                })));
        }
    }
}

fn create_peak_meter(core: &CoreRc, target_serial: u64, capture_sink: bool) -> Option<ActiveMeter> {
    let props = if capture_sink {
        properties! {
            *pipewire::keys::MEDIA_TYPE => "Audio",
            *pipewire::keys::MEDIA_CATEGORY => "Capture",
            *pipewire::keys::MEDIA_ROLE => "DSP",
            *pipewire::keys::APP_ID => "org.hyprcontrol",
            *pipewire::keys::NODE_NAME => "hyprcontrol-meter",
            *pipewire::keys::NODE_PASSIVE => "true",
            *pipewire::keys::NODE_DONT_RECONNECT => "true",
            "target.object" => target_serial.to_string(),
            *pipewire::keys::STREAM_CAPTURE_SINK => "true",
        }
    } else {
        properties! {
            *pipewire::keys::MEDIA_TYPE => "Audio",
            *pipewire::keys::MEDIA_CATEGORY => "Capture",
            *pipewire::keys::MEDIA_ROLE => "DSP",
            *pipewire::keys::APP_ID => "org.hyprcontrol",
            *pipewire::keys::NODE_NAME => "hyprcontrol-meter",
            *pipewire::keys::NODE_PASSIVE => "true",
            *pipewire::keys::NODE_DONT_RECONNECT => "true",
            "target.object" => target_serial.to_string(),
        }
    };

    let stream = StreamRc::new(core.clone(), "hyprcontrol-meter", props).ok()?;
    let peak = Arc::new(AtomicU32::new(0.0_f32.to_bits()));

    let listener = stream
        .add_local_listener_with_user_data(Arc::clone(&peak))
        .process(|stream, peak_atomic| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let datas = buffer.datas_mut();
            let Some(data) = datas.first_mut() else {
                return;
            };
            let chunk = data.chunk();
            let offset = chunk.offset() as usize;
            let size = chunk.size() as usize;
            let Some(slice) = data.data() else {
                return;
            };
            let end = offset.saturating_add(size).min(slice.len());
            if offset >= end {
                return;
            }
            let mut max_amp = 0.0_f32;
            let (chunks, _) = slice[offset..end].as_chunks::<4>();
            for &bytes in chunks {
                let sample = f32::from_ne_bytes(bytes);
                if sample.is_finite() {
                    let abs = sample.abs();
                    if abs > max_amp {
                        max_amp = abs;
                    }
                }
            }
            if max_amp > 0.0 {
                let clamped = max_amp.min(1.0);
                let mut current_bits = peak_atomic.load(Ordering::Relaxed);
                while clamped > f32::from_bits(current_bits) {
                    match peak_atomic.compare_exchange_weak(
                        current_bits,
                        clamped.to_bits(),
                        Ordering::AcqRel,
                        Ordering::Relaxed,
                    ) {
                        Ok(_) => break,
                        Err(actual) => current_bits = actual,
                    }
                }
            }
        })
        .register()
        .ok()?;

    let format_bytes = build_mono_f32_format_pod()?;
    let format_pod = Pod::from_bytes(&format_bytes)?;
    let mut params = [format_pod];
    stream
        .connect(
            Direction::Input,
            None,
            StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS,
            &mut params,
        )
        .ok()?;

    Some(ActiveMeter {
        _stream: stream,
        _listener: listener,
        target_serial,
        capture_sink,
        peak,
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "wires PipeWire main loop, registry listeners, tick timer, and command handler in one cohesive thread entry point"
)]
fn run_pipewire_thread(
    pw_rx: pipewire::channel::Receiver<AudioCommand>,
    event_tx: &async_channel::Sender<BackendEvent>,
) {
    pipewire::init();
    let mainloop = match MainLoopRc::new(None) {
        Ok(ml) => ml,
        Err(err) => {
            let _ = event_tx.try_send(BackendEvent::AudioUpdated(Box::new(AudioSnapshot {
                available: false,
                error: Some(format!("failed to create PipeWire main loop: {err}")),
                ..AudioSnapshot::default()
            })));
            return;
        }
    };

    let context = match ContextRc::new(&mainloop, None) {
        Ok(ctx) => ctx,
        Err(err) => {
            let _ = event_tx.try_send(BackendEvent::AudioUpdated(Box::new(AudioSnapshot {
                available: false,
                error: Some(format!("failed to create PipeWire context: {err}")),
                ..AudioSnapshot::default()
            })));
            return;
        }
    };

    let core = match context.connect_rc(None) {
        Ok(core) => core,
        Err(err) => {
            let _ = event_tx.try_send(BackendEvent::AudioUpdated(Box::new(AudioSnapshot {
                available: false,
                error: Some(format!("failed to connect to PipeWire: {err}")),
                ..AudioSnapshot::default()
            })));
            // Keep consuming shutdown / profile queries gracefully without crashing.
            let _ = RECONNECT_DELAY;
            let _recv = pw_rx.attach(mainloop.loop_(), {
                let ml = mainloop.clone();
                move |cmd| match cmd {
                    AudioCommand::ListBluetoothProfiles(reply) => {
                        let _ = reply.send(Err(AudioError::Unavailable(
                            "PipeWire daemon unavailable".to_owned(),
                        )
                        .into()));
                    }
                    AudioCommand::SetBluetoothDeviceProfile { reply, .. } => {
                        let _ = reply.send(Err(AudioError::Unavailable(
                            "PipeWire daemon unavailable".to_owned(),
                        )
                        .into()));
                    }
                    AudioCommand::Shutdown => {
                        ml.quit();
                    }
                    _ => {}
                }
            });
            mainloop.run();
            return;
        }
    };

    let registry = match core.get_registry_rc() {
        Ok(reg) => reg,
        Err(err) => {
            let _ = event_tx.try_send(BackendEvent::AudioUpdated(Box::new(AudioSnapshot {
                available: false,
                error: Some(format!("failed to bind PipeWire registry: {err}")),
                ..AudioSnapshot::default()
            })));
            return;
        }
    };

    let graph = Rc::new(RefCell::new(PipeWireGraph::new(event_tx.clone())));

    let schedule_snapshot: Rc<dyn Fn()> = {
        let graph = Rc::clone(&graph);
        Rc::new(move || {
            graph.borrow_mut().snapshot_dirty = true;
        })
    };

    let core_for_tick = core.clone();
    let graph_for_tick = Rc::clone(&graph);
    let _tick_timer = {
        let timer = mainloop.loop_().add_timer(move |_| {
            let mut g = graph_for_tick.borrow_mut();
            if g.snapshot_dirty {
                g.emit_snapshot();
                if g.meter_scope != AudioMeterScope::None {
                    g.reconcile_meters(&core_for_tick);
                }
            }
            if g.meter_scope != AudioMeterScope::None {
                g.flush_levels();
            }
        });
        timer.update_timer(Some(SNAPSHOT_DEBOUNCE), Some(LEVEL_TICK_INTERVAL));
        timer
    };

    let _core_listener = core
        .add_listener_local()
        .error(move |_id, _seq, _res, message| {
            tracing::debug!(error = message, "PipeWire core error");
        })
        .register();

    let _registry_listener = registry
        .add_listener_local()
        .global({
            let registry_rc = registry.clone();
            let graph = Rc::clone(&graph);
            let schedule = Rc::clone(&schedule_snapshot);
            move |global| {
                handle_global(&registry_rc, &graph, &schedule, global);
            }
        })
        .global_remove({
            let graph = Rc::clone(&graph);
            let schedule = Rc::clone(&schedule_snapshot);
            move |id| {
                let mut g = graph.borrow_mut();
                let mut changed = false;
                if g.default_metadata_id == Some(id) {
                    g.default_metadata = None;
                    g.default_metadata_listener = None;
                    g.default_metadata_id = None;
                    changed = true;
                }
                if g.devices.remove(&id).is_some() {
                    changed = true;
                }
                if g.nodes.remove(&id).is_some() {
                    g.target_objects.remove(&id);
                    g.meters.remove(&id);
                    changed = true;
                }
                if g.links.remove(&id).is_some() {
                    changed = true;
                }
                drop(g);
                if changed {
                    schedule();
                }
            }
        })
        .register();

    let _cmd_receiver = pw_rx.attach(mainloop.loop_(), {
        let graph = Rc::clone(&graph);
        let schedule = Rc::clone(&schedule_snapshot);
        let ml = mainloop.clone();
        move |cmd| match cmd {
            AudioCommand::Refresh => {
                let mut g = graph.borrow_mut();
                g.emit_snapshot();
                if g.meter_scope != AudioMeterScope::None {
                    g.reconcile_meters(&core);
                }
            }
            AudioCommand::SetMeterScope(scope) => {
                let mut g = graph.borrow_mut();
                g.meter_scope = scope;
                g.reconcile_meters(&core);
            }
            AudioCommand::SetSinkVolume { id, volume_percent }
            | AudioCommand::SetSourceVolume { id, volume_percent }
            | AudioCommand::SetPlaybackStreamVolume { id, volume_percent }
            | AudioCommand::SetRecordingStreamVolume { id, volume_percent } => {
                graph.borrow().set_node_volume(id, volume_percent);
            }
            AudioCommand::SetSinkMute { id, muted }
            | AudioCommand::SetSourceMute { id, muted }
            | AudioCommand::SetPlaybackStreamMute { id, muted }
            | AudioCommand::SetRecordingStreamMute { id, muted } => {
                graph.borrow().set_node_mute(id, muted);
            }
            AudioCommand::SetDefaultSink(name) => {
                graph
                    .borrow()
                    .set_default_node("default.configured.audio.sink", &name);
                schedule();
            }
            AudioCommand::SetDefaultSource(name) => {
                graph
                    .borrow()
                    .set_default_node("default.configured.audio.source", &name);
                schedule();
            }
            AudioCommand::MovePlaybackStream {
                stream_id,
                sink_serial,
            } => {
                graph.borrow().move_stream(stream_id, sink_serial);
                schedule();
            }
            AudioCommand::MoveRecordingStream {
                stream_id,
                source_serial,
            } => {
                graph.borrow().move_stream(stream_id, source_serial);
                schedule();
            }
            AudioCommand::SetCardProfile {
                device_id,
                profile_index,
            } => {
                let err = {
                    let g = graph.borrow();
                    if let Some(dev) = g.devices.get(&device_id) {
                        if let Some(bytes) = build_profile_pod(profile_index)
                            && let Some(pod) = Pod::from_bytes(&bytes)
                        {
                            dev.proxy.set_param(ParamType::Profile, 0, pod);
                            None
                        } else {
                            Some("failed to encode PipeWire profile pod".to_owned())
                        }
                    } else {
                        Some(format!("PipeWire device {device_id} not found"))
                    }
                };
                if let Some(msg) = err {
                    let mut snap = graph.borrow().build_snapshot();
                    snap.error = Some(msg);
                    let _ = graph
                        .borrow()
                        .event_tx
                        .try_send(BackendEvent::AudioUpdated(Box::new(snap)));
                } else {
                    schedule();
                }
            }
            AudioCommand::ListBluetoothProfiles(reply) => {
                let map = graph.borrow().list_bluetooth_profiles();
                let _ = reply.send(Ok(map));
            }
            AudioCommand::SetBluetoothDeviceProfile {
                device_id,
                profile_index,
                reply,
            } => {
                let result = {
                    let g = graph.borrow();
                    if let Some(dev) = g.devices.get(&device_id) {
                        if let Some(bytes) = build_profile_pod(profile_index)
                            && let Some(pod) = Pod::from_bytes(&bytes)
                        {
                            dev.proxy.set_param(ParamType::Profile, 0, pod);
                            Ok(())
                        } else {
                            Err(AudioError::Operation(
                                "failed to encode PipeWire profile pod".to_owned(),
                            )
                            .into())
                        }
                    } else {
                        Err(
                            AudioError::Operation(format!("PipeWire device {device_id} not found"))
                                .into(),
                        )
                    }
                };
                let _ = reply.send(result);
                schedule();
            }
            AudioCommand::Shutdown => {
                graph.borrow_mut().meters.clear();
                ml.quit();
            }
        }
    });

    // Trigger initial snapshot after registry sync burst.
    schedule_snapshot();
    mainloop.run();
}

#[expect(
    clippy::too_many_lines,
    reason = "dispatches Metadata, Device, Node, and Link globals in one cohesive registry handler"
)]
fn handle_global(
    registry: &RegistryRc,
    graph: &Rc<RefCell<PipeWireGraph>>,
    schedule: &Rc<dyn Fn()>,
    global: &GlobalObject<&DictRef>,
) {
    let Some(props) = global.props else {
        return;
    };
    match global.type_ {
        ObjectType::Metadata if props.get("metadata.name") == Some("default") => {
            if let Ok(metadata) = registry.bind::<Metadata, _>(global) {
                let graph_cb = Rc::clone(graph);
                let schedule_cb = Rc::clone(schedule);
                let listener = metadata
                    .add_listener_local()
                    .property(move |subject, key, _type, value| {
                        let mut g = graph_cb.borrow_mut();
                        let mut changed = false;
                        match (subject, key) {
                            (0, Some("default.audio.sink")) => {
                                g.default_sink_name =
                                    value.and_then(parse_default_metadata_node_name);
                                changed = true;
                            }
                            (0, Some("default.audio.source")) => {
                                g.default_source_name =
                                    value.and_then(parse_default_metadata_node_name);
                                changed = true;
                            }
                            (id, Some("target.object")) => {
                                if let Some(val) = value.map(str::trim).filter(|s| !s.is_empty()) {
                                    g.target_objects.insert(id, val.to_owned());
                                } else {
                                    g.target_objects.remove(&id);
                                }
                                changed = true;
                            }
                            _ => {}
                        }
                        drop(g);
                        if changed {
                            schedule_cb();
                        }
                        0
                    })
                    .register();
                let mut g = graph.borrow_mut();
                g.default_metadata_id = Some(global.id);
                g.default_metadata = Some(metadata);
                g.default_metadata_listener = Some(listener);
            }
        }
        ObjectType::Device => {
            let media_class = props.get("media.class").unwrap_or("");
            let device_name = props.get("device.name").unwrap_or("");
            if !media_class.contains("Audio") && !device_name.starts_with("bluez_card.") {
                return;
            }
            if let Ok(device) = registry.bind::<Device, _>(global) {
                let dev_id = global.id;
                let graph_cb = Rc::clone(graph);
                let schedule_cb = Rc::clone(schedule);
                let listener = device
                    .add_listener_local()
                    .param(move |_seq, id, _index, _next, param| {
                        let Some(pod) = param else {
                            return;
                        };
                        let mut g = graph_cb.borrow_mut();
                        let Some(entry) = g.devices.get_mut(&dev_id) else {
                            return;
                        };
                        let mut changed = false;
                        if id == ParamType::Route
                            && let Some(route) = parse_route_pod(pod)
                        {
                            entry.routes.insert(route.index, route);
                            changed = true;
                        } else if id == ParamType::EnumProfile
                            && let Some(profile) = parse_enum_profile_pod(pod)
                        {
                            entry.profiles.insert(profile.index, profile);
                            changed = true;
                        } else if id == ParamType::Profile
                            && let Some(active_idx) = parse_active_profile_pod(pod)
                        {
                            entry.active_profile_index = Some(active_idx);
                            changed = true;
                        }
                        drop(g);
                        if changed {
                            schedule_cb();
                        }
                    })
                    .register();
                device.subscribe_params(&[
                    ParamType::Route,
                    ParamType::EnumProfile,
                    ParamType::Profile,
                ]);
                device.enum_params(0, Some(ParamType::Route), 0, u32::MAX);
                device.enum_params(0, Some(ParamType::EnumProfile), 0, u32::MAX);
                device.enum_params(0, Some(ParamType::Profile), 0, u32::MAX);

                let description = props
                    .get("device.description")
                    .or_else(|| props.get("device.nick"))
                    .or_else(|| props.get("device.name"))
                    .unwrap_or("Audio Device")
                    .to_owned();
                graph.borrow_mut().devices.insert(
                    dev_id,
                    DeviceEntry {
                        proxy: device,
                        _listener: listener,
                        id: dev_id,
                        device_name: device_name.to_owned(),
                        description,
                        routes: HashMap::new(),
                        profiles: HashMap::new(),
                        active_profile_index: None,
                    },
                );
            }
        }
        ObjectType::Node => {
            let Some(kind) = props
                .get("media.class")
                .and_then(NodeKind::from_media_class)
            else {
                return;
            };
            if let Ok(node) = registry.bind::<Node, _>(global) {
                let node_id = global.id;
                let serial = props
                    .get("object.serial")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let name = props.get("node.name").unwrap_or("").to_owned();
                let description = props
                    .get("node.description")
                    .or_else(|| props.get("node.nick"))
                    .or_else(|| props.get("node.name"))
                    .unwrap_or("Audio Device")
                    .to_owned();
                let raw_app_name = props.get("application.name").map(str::trim);
                let has_app_name = raw_app_name.is_some_and(|s| !s.is_empty());
                let app_name = raw_app_name
                    .filter(|s| !s.is_empty())
                    .or_else(|| props.get("node.name"))
                    .unwrap_or("Application")
                    .to_owned();
                let app_id = props.get("application.id").map(str::to_owned);
                let media_name = props
                    .get("media.name")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let is_passive = props.get("node.passive") == Some("true");
                let device_id = props.get("device.id").and_then(|s| s.parse::<u32>().ok());
                let card_profile_device = props
                    .get("card.profile.device")
                    .and_then(|s| s.parse::<i32>().ok());

                let graph_info = Rc::clone(graph);
                let schedule_info = Rc::clone(schedule);
                let graph_param = Rc::clone(graph);
                let schedule_param = Rc::clone(schedule);
                let listener = node
                    .add_listener_local()
                    .info(move |info| {
                        let mut g = graph_info.borrow_mut();
                        let Some(entry) = g.nodes.get_mut(&node_id) else {
                            return;
                        };
                        let paused = !matches!(info.state(), NodeState::Running);
                        let mut changed = entry.paused != paused;
                        entry.paused = paused;
                        if let Some(d) = info.props() {
                            if let Some(v) =
                                d.get("media.name").map(str::trim).filter(|s| !s.is_empty())
                                && entry.media_name.as_deref() != Some(v)
                            {
                                entry.media_name = Some(v.to_owned());
                                changed = true;
                            }
                            if let Some(v) = d
                                .get("application.name")
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                && entry.app_name != v
                            {
                                v.clone_into(&mut entry.app_name);
                                entry.has_app_name = true;
                                changed = true;
                            }
                            if let Some(v) =
                                d.get("object.serial").and_then(|s| s.parse::<u64>().ok())
                            {
                                entry.serial = v;
                            }
                        }
                        drop(g);
                        if changed {
                            schedule_info();
                        }
                    })
                    .param(move |_seq, id, _index, _next, param| {
                        if id != ParamType::Props {
                            return;
                        }
                        let Some(pod) = param else {
                            return;
                        };
                        let Some((vol_pct, ch_count, muted)) = parse_props_pod(pod) else {
                            return;
                        };
                        let mut g = graph_param.borrow_mut();
                        let Some(entry) = g.nodes.get_mut(&node_id) else {
                            return;
                        };
                        let mut changed = false;
                        if let Some(v) = vol_pct
                            && entry.volume_percent != v
                        {
                            entry.volume_percent = v;
                            changed = true;
                        }
                        if let Some(c) = ch_count
                            && entry.channel_count != c
                        {
                            entry.channel_count = c;
                            changed = true;
                        }
                        if let Some(m) = muted
                            && entry.muted != m
                        {
                            entry.muted = m;
                            changed = true;
                        }
                        drop(g);
                        if changed {
                            schedule_param();
                        }
                    })
                    .register();

                node.subscribe_params(&[ParamType::Props]);
                node.enum_params(0, Some(ParamType::Props), 0, u32::MAX);

                graph.borrow_mut().nodes.insert(
                    node_id,
                    NodeEntry {
                        proxy: node,
                        _listener: listener,
                        id: node_id,
                        serial,
                        kind,
                        name,
                        description,
                        app_name,
                        app_id,
                        media_name,
                        is_passive,
                        has_app_name,
                        device_id,
                        card_profile_device,
                        volume_percent: 100,
                        channel_count: 2,
                        muted: false,
                        paused: true,
                    },
                );
                schedule();
            }
        }
        ObjectType::Link => {
            if let (Some(out_id), Some(in_id)) = (
                props
                    .get("link.output.node")
                    .and_then(|s| s.parse::<u32>().ok()),
                props
                    .get("link.input.node")
                    .and_then(|s| s.parse::<u32>().ok()),
            ) {
                graph.borrow_mut().links.insert(
                    global.id,
                    LinkEntry {
                        output_node_id: out_id,
                        input_node_id: in_id,
                    },
                );
                schedule();
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// SPA Pod Parsing & Serialization Helpers
// ---------------------------------------------------------------------------

fn parse_props_pod(pod: &Pod) -> Option<(Option<u16>, Option<u8>, Option<bool>)> {
    let (_, value) = PodDeserializer::deserialize_any_from(pod.as_bytes()).ok()?;
    let Value::Object(obj) = value else {
        return None;
    };
    Some(extract_props_from_object(&obj))
}

fn extract_props_from_object(obj: &Object) -> (Option<u16>, Option<u8>, Option<bool>) {
    let mut channel_vol_pct = None;
    let mut scalar_vol_pct = None;
    let mut channel_count = None;
    let mut muted = None;

    for prop in &obj.properties {
        match prop.key {
            sys::SPA_PROP_channelVolumes => {
                if let Value::ValueArray(ValueArray::Float(ref vols)) = prop.value
                    && !vols.is_empty()
                {
                    #[expect(
                        clippy::cast_precision_loss,
                        reason = "audio channel counts are small integers (1..=32) exact in f32"
                    )]
                    let avg = vols.iter().copied().sum::<f32>() / vols.len() as f32;
                    channel_vol_pct = Some(pipewire_linear_to_percent(avg));
                    channel_count = u8::try_from(vols.len()).ok();
                }
            }
            sys::SPA_PROP_volume => {
                if let Value::Float(v) = prop.value {
                    scalar_vol_pct = Some(pipewire_linear_to_percent(v));
                }
            }
            sys::SPA_PROP_mute => {
                if let Value::Bool(m) = prop.value {
                    muted = Some(m);
                }
            }
            _ => {}
        }
    }

    (channel_vol_pct.or(scalar_vol_pct), channel_count, muted)
}

fn parse_route_pod(pod: &Pod) -> Option<RouteInfo> {
    let (_, value) = PodDeserializer::deserialize_any_from(pod.as_bytes()).ok()?;
    let Value::Object(obj) = value else {
        return None;
    };
    let mut info = RouteInfo {
        volume_percent: 100,
        channel_count: 2,
        ..RouteInfo::default()
    };
    let mut has_index = false;
    let mut has_device = false;

    for prop in &obj.properties {
        match prop.key {
            sys::SPA_PARAM_ROUTE_index => {
                if let Value::Int(idx) = prop.value {
                    info.index = idx;
                    has_index = true;
                }
            }
            sys::SPA_PARAM_ROUTE_device => {
                if let Value::Int(dev) = prop.value {
                    info.device = dev;
                    has_device = true;
                }
            }
            sys::SPA_PARAM_ROUTE_direction => {
                if let Value::Id(dir) = prop.value {
                    info.direction = dir.0;
                }
            }
            sys::SPA_PARAM_ROUTE_description => {
                if let Value::String(ref desc) = prop.value {
                    let trimmed = desc.trim();
                    if !trimmed.is_empty() {
                        info.description = Some(trimmed.to_owned());
                    }
                }
            }
            sys::SPA_PARAM_ROUTE_props => {
                if let Value::Object(ref props_obj) = prop.value {
                    let (vol, ch, mute) = extract_props_from_object(props_obj);
                    if let Some(v) = vol {
                        info.volume_percent = v;
                    }
                    if let Some(c) = ch {
                        info.channel_count = c;
                    }
                    if let Some(m) = mute {
                        info.muted = m;
                    }
                }
            }
            _ => {}
        }
    }

    (has_index && has_device).then_some(info)
}

fn parse_enum_profile_pod(pod: &Pod) -> Option<ProfileInfo> {
    let (_, value) = PodDeserializer::deserialize_any_from(pod.as_bytes()).ok()?;
    let Value::Object(obj) = value else {
        return None;
    };
    let mut index = None;
    let mut description = None;
    let mut available = true;
    let mut priority = 0;

    for prop in &obj.properties {
        match prop.key {
            sys::SPA_PARAM_PROFILE_index => {
                if let Value::Int(idx) = prop.value {
                    index = u32::try_from(idx).ok();
                }
            }
            sys::SPA_PARAM_PROFILE_description => {
                if let Value::String(ref desc) = prop.value {
                    description = Some(desc.clone());
                }
            }
            sys::SPA_PARAM_PROFILE_name => {
                if description.is_none()
                    && let Value::String(ref name) = prop.value
                {
                    description = Some(name.clone());
                }
            }
            sys::SPA_PARAM_PROFILE_available => {
                if let Value::Id(avail) = prop.value {
                    available = avail.0 != sys::SPA_PARAM_AVAILABILITY_no;
                }
            }
            sys::SPA_PARAM_PROFILE_priority => {
                if let Value::Int(prio) = prop.value {
                    priority = u32::try_from(prio).unwrap_or(0);
                }
            }
            _ => {}
        }
    }

    Some(ProfileInfo {
        index: index?,
        description: description?,
        available,
        priority,
    })
}

fn parse_active_profile_pod(pod: &Pod) -> Option<u32> {
    let (_, value) = PodDeserializer::deserialize_any_from(pod.as_bytes()).ok()?;
    let Value::Object(obj) = value else {
        return None;
    };
    for prop in &obj.properties {
        if prop.key == sys::SPA_PARAM_PROFILE_index
            && let Value::Int(idx) = prop.value
        {
            return u32::try_from(idx).ok();
        }
    }
    None
}

fn serialize_value(value: &Value) -> Option<Vec<u8>> {
    let mut buffer = Vec::new();
    PodSerializer::serialize(Cursor::new(&mut buffer), value).ok()?;
    Some(buffer)
}

fn build_props_volume_pod(channels: usize, linear: f32) -> Option<Vec<u8>> {
    let vols = vec![linear; channels.max(1)];
    let obj = Value::Object(Object {
        type_: SpaTypes::ObjectParamProps.as_raw(),
        id: ParamType::Props.as_raw(),
        properties: vec![Property::new(
            sys::SPA_PROP_channelVolumes,
            Value::ValueArray(ValueArray::Float(vols)),
        )],
    });
    serialize_value(&obj)
}

fn build_props_mute_pod(muted: bool) -> Option<Vec<u8>> {
    let obj = Value::Object(Object {
        type_: SpaTypes::ObjectParamProps.as_raw(),
        id: ParamType::Props.as_raw(),
        properties: vec![Property::new(sys::SPA_PROP_mute, Value::Bool(muted))],
    });
    serialize_value(&obj)
}

fn build_route_volume_pod(
    route_index: i32,
    route_device: i32,
    channels: usize,
    linear: f32,
) -> Option<Vec<u8>> {
    let vols = vec![linear; channels.max(1)];
    let props_obj = Value::Object(Object {
        type_: SpaTypes::ObjectParamProps.as_raw(),
        id: ParamType::Props.as_raw(),
        properties: vec![Property::new(
            sys::SPA_PROP_channelVolumes,
            Value::ValueArray(ValueArray::Float(vols)),
        )],
    });
    let route_obj = Value::Object(Object {
        type_: SpaTypes::ObjectParamRoute.as_raw(),
        id: ParamType::Route.as_raw(),
        properties: vec![
            Property::new(sys::SPA_PARAM_ROUTE_index, Value::Int(route_index)),
            Property::new(sys::SPA_PARAM_ROUTE_device, Value::Int(route_device)),
            Property::new(sys::SPA_PARAM_ROUTE_props, props_obj),
            Property::new(sys::SPA_PARAM_ROUTE_save, Value::Bool(true)),
        ],
    });
    serialize_value(&route_obj)
}

fn build_route_mute_pod(route_index: i32, route_device: i32, muted: bool) -> Option<Vec<u8>> {
    let props_obj = Value::Object(Object {
        type_: SpaTypes::ObjectParamProps.as_raw(),
        id: ParamType::Props.as_raw(),
        properties: vec![Property::new(sys::SPA_PROP_mute, Value::Bool(muted))],
    });
    let route_obj = Value::Object(Object {
        type_: SpaTypes::ObjectParamRoute.as_raw(),
        id: ParamType::Route.as_raw(),
        properties: vec![
            Property::new(sys::SPA_PARAM_ROUTE_index, Value::Int(route_index)),
            Property::new(sys::SPA_PARAM_ROUTE_device, Value::Int(route_device)),
            Property::new(sys::SPA_PARAM_ROUTE_props, props_obj),
            Property::new(sys::SPA_PARAM_ROUTE_save, Value::Bool(true)),
        ],
    });
    serialize_value(&route_obj)
}

fn build_profile_pod(profile_index: u32) -> Option<Vec<u8>> {
    let idx = i32::try_from(profile_index).ok()?;
    let obj = Value::Object(Object {
        type_: SpaTypes::ObjectParamProfile.as_raw(),
        id: ParamType::Profile.as_raw(),
        properties: vec![
            Property::new(sys::SPA_PARAM_PROFILE_index, Value::Int(idx)),
            Property::new(sys::SPA_PARAM_PROFILE_save, Value::Bool(true)),
        ],
    });
    serialize_value(&obj)
}

fn build_mono_f32_format_pod() -> Option<Vec<u8>> {
    let obj = Value::Object(Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: vec![
            Property::new(
                sys::SPA_FORMAT_mediaType,
                Value::Id(pipewire::spa::utils::Id(sys::SPA_MEDIA_TYPE_audio)),
            ),
            Property::new(
                sys::SPA_FORMAT_mediaSubtype,
                Value::Id(pipewire::spa::utils::Id(sys::SPA_MEDIA_SUBTYPE_raw)),
            ),
            Property::new(
                sys::SPA_FORMAT_AUDIO_format,
                Value::Id(pipewire::spa::utils::Id(sys::SPA_AUDIO_FORMAT_F32)),
            ),
            Property::new(sys::SPA_FORMAT_AUDIO_channels, Value::Int(1)),
        ],
    });
    serialize_value(&obj)
}

#[cfg(test)]
mod tests {
    mod audio_service {
        use std::sync::{Arc, Mutex};

        use crate::backend::audio::{AudioCommand, AudioService};
        use crate::backend::traits::{AudioAdapter, AudioError, BackendError};
        use crate::models::{AudioMeterScope, AudioSnapshot, BackendEvent};

        #[derive(Default)]
        struct FakeAudioAdapter {
            calls: Mutex<Vec<String>>,
            fail_next: Mutex<Option<String>>,
            snapshot: Mutex<AudioSnapshot>,
        }

        #[expect(
            clippy::unused_async_trait_impl,
            reason = "test double implements async-returning AudioAdapter trait directly"
        )]
        impl AudioAdapter for FakeAudioAdapter {
            async fn snapshot(&self) -> Result<AudioSnapshot, BackendError> {
                Ok(self
                    .snapshot
                    .lock()
                    .map_or_else(|_| AudioSnapshot::default(), |g| g.clone()))
            }

            async fn set_meter_scope(&self, scope: AudioMeterScope) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("scope:{scope:?}"));
                }
                Ok(())
            }

            async fn set_sink_volume(
                &self,
                id: u32,
                volume_percent: u16,
            ) -> Result<(), BackendError> {
                if let Ok(mut fail) = self.fail_next.lock()
                    && let Some(msg) = fail.take()
                {
                    return Err(AudioError::Operation(msg).into());
                }
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("sink_vol:{id}:{volume_percent}"));
                }
                Ok(())
            }

            async fn set_sink_mute(&self, id: u32, muted: bool) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("sink_mute:{id}:{muted}"));
                }
                Ok(())
            }

            async fn set_default_sink(&self, name: &str) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("default_sink:{name}"));
                }
                Ok(())
            }

            async fn set_source_volume(
                &self,
                id: u32,
                volume_percent: u16,
            ) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("source_vol:{id}:{volume_percent}"));
                }
                Ok(())
            }

            async fn set_source_mute(&self, id: u32, muted: bool) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("source_mute:{id}:{muted}"));
                }
                Ok(())
            }

            async fn set_default_source(&self, name: &str) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("default_source:{name}"));
                }
                Ok(())
            }

            async fn set_playback_stream_volume(
                &self,
                id: u32,
                volume_percent: u16,
            ) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("play_vol:{id}:{volume_percent}"));
                }
                Ok(())
            }

            async fn set_playback_stream_mute(
                &self,
                id: u32,
                muted: bool,
            ) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("play_mute:{id}:{muted}"));
                }
                Ok(())
            }

            async fn move_playback_stream(
                &self,
                stream_id: u32,
                sink_serial: u64,
            ) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("move_play:{stream_id}:{sink_serial}"));
                }
                Ok(())
            }

            async fn set_recording_stream_volume(
                &self,
                id: u32,
                volume_percent: u16,
            ) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("rec_vol:{id}:{volume_percent}"));
                }
                Ok(())
            }

            async fn set_recording_stream_mute(
                &self,
                id: u32,
                muted: bool,
            ) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("rec_mute:{id}:{muted}"));
                }
                Ok(())
            }

            async fn move_recording_stream(
                &self,
                stream_id: u32,
                source_serial: u64,
            ) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("move_rec:{stream_id}:{source_serial}"));
                }
                Ok(())
            }

            async fn set_card_profile(
                &self,
                device_id: u32,
                profile_index: u32,
            ) -> Result<(), BackendError> {
                if let Ok(mut calls) = self.calls.lock() {
                    calls.push(format!("card_profile:{device_id}:{profile_index}"));
                }
                Ok(())
            }
        }

        #[tokio::test]
        async fn dispatches_commands_and_emits_errors_on_failure() {
            let adapter = Arc::new(FakeAudioAdapter::default());
            let (tx, rx) = async_channel::unbounded();
            let mut service = AudioService::new(Arc::clone(&adapter), tx);

            service
                .handle_command(AudioCommand::SetMeterScope(AudioMeterScope::Output))
                .await;
            service
                .handle_command(AudioCommand::SetSinkVolume {
                    id: 79,
                    volume_percent: 120,
                })
                .await;
            service
                .handle_command(AudioCommand::MovePlaybackStream {
                    stream_id: 101,
                    sink_serial: 384,
                })
                .await;
            service
                .handle_command(AudioCommand::SetCardProfile {
                    device_id: 84,
                    profile_index: 2,
                })
                .await;

            assert!(matches!(rx.recv().await, Ok(BackendEvent::AudioUpdated(_))));
            assert!(matches!(rx.recv().await, Ok(BackendEvent::AudioUpdated(_))));
            assert!(matches!(rx.recv().await, Ok(BackendEvent::AudioUpdated(_))));
            assert!(matches!(rx.recv().await, Ok(BackendEvent::AudioUpdated(_))));

            if let Ok(mut fail) = adapter.fail_next.lock() {
                *fail = Some("sink gone".to_owned());
            }
            service
                .handle_command(AudioCommand::SetSinkVolume {
                    id: 79,
                    volume_percent: 50,
                })
                .await;
            let event = rx.recv().await;
            assert!(matches!(
                event,
                Ok(BackendEvent::AudioUpdated(snap)) if snap.error.as_deref().is_some_and(|e| e.contains("sink gone"))
            ));

            let recorded = adapter
                .calls
                .lock()
                .map_or_else(|_| Vec::new(), |g| g.clone());
            assert_eq!(
                recorded,
                vec![
                    "scope:Output",
                    "sink_vol:79:120",
                    "move_play:101:384",
                    "card_profile:84:2"
                ]
            );
        }
    }

    mod spa_pods {
        use pipewire::spa::pod::Pod;

        use crate::backend::audio::{
            build_mono_f32_format_pod, build_profile_pod, build_props_mute_pod,
            build_props_volume_pod, build_route_mute_pod, build_route_volume_pod,
            parse_active_profile_pod, parse_props_pod, parse_route_pod,
        };

        #[test]
        fn roundtrips_props_volume_and_mute_pods() {
            let vol_bytes = build_props_volume_pod(2, 0.512);
            assert!(vol_bytes.is_some());
            if let Some(bytes) = vol_bytes
                && let Some(pod) = Pod::from_bytes(&bytes)
            {
                let parsed = parse_props_pod(pod);
                assert_eq!(parsed, Some((Some(80), Some(2), None)));
            }

            let mute_bytes = build_props_mute_pod(true);
            assert!(mute_bytes.is_some());
            if let Some(bytes) = mute_bytes
                && let Some(pod) = Pod::from_bytes(&bytes)
            {
                let parsed = parse_props_pod(pod);
                assert_eq!(parsed, Some((None, None, Some(true))));
            }
        }

        #[test]
        fn roundtrips_route_and_profile_pods() {
            let route_bytes = build_route_volume_pod(3, 5, 2, 1.0);
            assert!(route_bytes.is_some());
            if let Some(bytes) = route_bytes
                && let Some(pod) = Pod::from_bytes(&bytes)
            {
                let parsed = parse_route_pod(pod);
                assert!(
                    parsed
                        .is_some_and(|r| r.index == 3 && r.device == 5 && r.volume_percent == 100)
                );
            }

            let route_mute = build_route_mute_pod(3, 5, true);
            assert!(route_mute.is_some());
            if let Some(bytes) = route_mute
                && let Some(pod) = Pod::from_bytes(&bytes)
            {
                let parsed = parse_route_pod(pod);
                assert!(parsed.is_some_and(|r| r.muted));
            }

            let prof_bytes = build_profile_pod(131_076);
            assert!(prof_bytes.is_some());
            if let Some(bytes) = prof_bytes
                && let Some(pod) = Pod::from_bytes(&bytes)
            {
                assert_eq!(parse_active_profile_pod(pod), Some(131_076));
            }

            assert!(build_mono_f32_format_pod().is_some());
        }
    }
}
