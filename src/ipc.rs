//! Single-instance Unix domain socket IPC and Hyprland window focusing.

use std::fs;
use std::io::{ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::net::UnixListener;

use crate::cli::ActiveTab;
use crate::models::BackendEvent;

/// Maximum bytes read from a single IPC client message.
const MAX_IPC_MESSAGE_BYTES: u64 = 4096;

/// Hyprland IPC batch command pulling the window to the active workspace and focusing it.
const HYPRLAND_FOCUS_BATCH: &str =
    "[[BATCH]]dispatch movetoworkspace current,class:^hyprcontrol$;dispatch focuswindow class:^hyprcontrol$";

/// Errors produced by the single-instance IPC client or server.
#[derive(Debug, Error)]
pub enum IpcError {
    /// Failed to connect to an existing IPC socket.
    #[error("failed to connect to IPC socket: {0}")]
    Connect(#[source] std::io::Error),
    /// Failed to bind the IPC server socket.
    #[error("failed to bind IPC socket: {0}")]
    Bind(#[source] std::io::Error),
    /// Failed to serialize or write an IPC payload.
    #[error("failed to write IPC message: {0}")]
    Write(#[source] std::io::Error),
    /// Failed to encode/decode JSON IPC message.
    #[error("failed to serialize IPC message: {0}")]
    Json(#[from] serde_json::Error),
}

/// JSON message exchanged over the `hyprcontrol` Unix socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcMessage {
    /// Optional tab to activate on the existing window.
    pub tab: Option<ActiveTab>,
}

/// Abstraction for pulling and focusing an already-running window.
pub trait WindowFocuser {
    /// Focuses the existing `HyprControl` window if supported by the compositor.
    fn focus_existing(&self);
}

/// Production [`WindowFocuser`] that dispatches a batch command over Hyprland's IPC socket.
pub struct HyprlandSocketFocuser;

impl WindowFocuser for HyprlandSocketFocuser {
    fn focus_existing(&self) {
        focus_hyprland_window();
    }
}

/// No-op [`WindowFocuser`] for unit and integration tests.
pub struct NoopFocuser;

impl WindowFocuser for NoopFocuser {
    fn focus_existing(&self) {}
}

/// Returns the path to the single-instance Unix domain socket.
///
/// Uses `$XDG_RUNTIME_DIR/hyprcontrol.sock` when available, otherwise falls
/// back to `/tmp/hyprcontrol-<uid>.sock`.
#[must_use]
pub fn socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir).join("hyprcontrol.sock");
    }
    let uid = current_uid_string();
    PathBuf::from(format!("/tmp/hyprcontrol-{uid}.sock"))
}

/// Attempts to notify an already-running `HyprControl` instance and focus its window.
///
/// Returns `Ok(true)` if an existing instance accepted the message, or `Ok(false)`
/// if no live instance was found (stale sockets are cleaned up automatically).
///
/// # Errors
///
/// Returns an [`IpcError`] if connecting fails for a reason other than a missing or
/// refused socket, or if writing the message fails.
pub fn try_activate_existing(tab: Option<ActiveTab>) -> Result<bool, IpcError> {
    try_activate_existing_with(&socket_path(), tab, &HyprlandSocketFocuser)
}

/// Testable variant of [`try_activate_existing`] accepting an explicit socket path and focuser.
///
/// # Errors
///
/// Returns an [`IpcError`] if connecting fails unexpectedly or writing the message fails.
pub fn try_activate_existing_with(
    path: &Path,
    tab: Option<ActiveTab>,
    focuser: &impl WindowFocuser,
) -> Result<bool, IpcError> {
    match UnixStream::connect(path) {
        Ok(mut stream) => {
            let mut payload = serde_json::to_vec(&IpcMessage { tab })?;
            payload.push(b'\n');
            stream.write_all(&payload).map_err(IpcError::Write)?;
            stream.flush().map_err(IpcError::Write)?;
            focuser.focus_existing();
            Ok(true)
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) if err.kind() == ErrorKind::ConnectionRefused => {
            // CONTEXT: Remove stale socket file left behind after an unclean exit.
            let _ = fs::remove_file(path);
            Ok(false)
        }
        Err(err) => Err(IpcError::Connect(err)),
    }
}

/// Sends the Hyprland batch command to move `hyprcontrol` to the current workspace and focus it.
///
/// Silently returns if not running under Hyprland or if the socket is unavailable.
pub fn focus_hyprland_window() {
    let (Some(runtime_dir), Some(signature)) = (
        std::env::var_os("XDG_RUNTIME_DIR"),
        std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE"),
    ) else {
        return;
    };
    let hypr_sock = PathBuf::from(runtime_dir)
        .join("hypr")
        .join(signature)
        .join(".socket.sock");
    if let Ok(mut stream) = UnixStream::connect(hypr_sock) {
        let _ = stream.write_all(HYPRLAND_FOCUS_BATCH.as_bytes());
        let _ = stream.flush();
    }
}

/// RAII guard that removes the IPC socket file when dropped.
pub struct SocketGuard {
    path: PathBuf,
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Binds the IPC Unix socket listener at `path`, removing any stale socket first.
///
/// # Errors
///
/// Returns [`IpcError::Bind`] if binding the listener fails.
pub fn bind_ipc_listener(path: &Path) -> Result<(UnixListener, SocketGuard), IpcError> {
    if let Err(err) = fs::remove_file(path)
        && err.kind() != ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), error = %err, "failed to remove stale IPC socket");
    }
    let listener = UnixListener::bind(path).map_err(IpcError::Bind)?;
    Ok((
        listener,
        SocketGuard {
            path: path.to_path_buf(),
        },
    ))
}

/// Runs the IPC accept loop until the listener errors or the channel closes.
pub async fn run_ipc_server(listener: UnixListener, tx: async_channel::Sender<BackendEvent>) {
    loop {
        let (stream, _) = match listener.accept().await {
            Ok(pair) => pair,
            Err(err) => {
                tracing::warn!(error = %err, "IPC accept failed");
                break;
            }
        };

        let tx_clone = tx.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stream.take(MAX_IPC_MESSAGE_BYTES));
            let mut line = String::new();
            match reader.read_line(&mut line).await {
                Ok(0) => {}
                Ok(_) => match serde_json::from_str::<IpcMessage>(&line) {
                    Ok(msg) => {
                        if tx_clone
                            .send(BackendEvent::FocusAndSwitchTab(msg.tab))
                            .await
                            .is_err()
                        {
                            tracing::debug!("IPC event receiver dropped");
                        }
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "ignoring invalid IPC message");
                    }
                },
                Err(err) => {
                    tracing::warn!(error = %err, "failed reading IPC message");
                }
            }
        });
    }
}

fn current_uid_string() -> String {
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:")
                && let Some(uid) = rest.split_whitespace().next()
            {
                return uid.to_owned();
            }
        }
    }
    std::env::var("USER").unwrap_or_else(|_| "user".to_owned())
}

#[cfg(test)]
mod tests {
    mod ipc_messages {
        use std::os::unix::net::UnixListener as StdUnixListener;
        use std::time::{SystemTime, UNIX_EPOCH};

        use crate::cli::ActiveTab;
        use crate::ipc::{IpcMessage, NoopFocuser, try_activate_existing_with};

        fn temp_socket_path(label: &str) -> std::path::PathBuf {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            std::env::temp_dir().join(format!("hyprcontrol-test-{label}-{nanos}.sock"))
        }

        #[test]
        fn roundtrips_json_message() {
            let msg = IpcMessage {
                tab: Some(ActiveTab::Bluetooth),
            };
            let encoded = serde_json::to_string(&msg);
            assert!(encoded.is_ok());
            if let Ok(json) = encoded {
                let decoded = serde_json::from_str::<IpcMessage>(&json);
                assert_eq!(decoded.ok(), Some(msg));
            }
        }

        #[test]
        fn removes_stale_socket_when_connection_refused() {
            let path = temp_socket_path("stale");
            let listener = StdUnixListener::bind(&path);
            assert!(listener.is_ok());
            drop(listener);
            assert!(path.exists());

            let result = try_activate_existing_with(&path, Some(ActiveTab::Wifi), &NoopFocuser);
            assert_eq!(result.ok(), Some(false));
            assert!(!path.exists());
        }

        #[test]
        fn returns_false_when_socket_missing() {
            let path = temp_socket_path("missing");
            let result = try_activate_existing_with(&path, Some(ActiveTab::Battery), &NoopFocuser);
            assert_eq!(result.ok(), Some(false));
        }
    }
}
