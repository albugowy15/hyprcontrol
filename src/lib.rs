//! `HyprControl` — a lightweight native Wayland/Hyprland system control center.
//!
//! Built with pure GPUI (`gpui 0.3.0`) on the main thread and a dedicated
//! multi-thread Tokio runtime in [`backend`] for `NetworkManager` (`nmrs`),
//! `BlueZ` (`zbus`), `UPower` / sysfs battery monitoring, power profile
//! switching (`asusctl` with `powerprofilesdaemon` fallback), and the
//! single-instance Unix socket IPC listener ([`ipc`]).

pub mod backend;
pub mod cli;
pub mod config;
pub mod ipc;
pub mod models;
pub mod ui;
