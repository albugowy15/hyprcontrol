//! Integration tests exercising the public `hyprcontrol` IPC and `MockBackendClient` APIs.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hyprcontrol::backend::traits::{BackendClient, MockBackendClient};
use hyprcontrol::cli::ActiveTab;
use hyprcontrol::ipc::{
    NoopFocuser, bind_ipc_listener, run_ipc_server, try_activate_existing_with,
};
use hyprcontrol::models::{
    BackendCommand, BackendEvent, BatteryMetrics, BatterySnapshot, BatteryStatus,
    PowerProfileBackendKind, PowerProfileState,
};

fn unique_socket_path(label: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("hyprcontrol-int-{label}-{nanos}.sock"))
}

#[tokio::test]
async fn ipc_client_delivers_tab_switch_event_to_server() {
    let path = unique_socket_path("roundtrip");
    let listener_pair = bind_ipc_listener(&path);
    assert!(listener_pair.is_ok());
    let Ok((listener, _guard)) = listener_pair else {
        return;
    };

    let (tx, rx) = async_channel::unbounded();
    let server = tokio::spawn(run_ipc_server(listener, tx));

    let activated = tokio::task::spawn_blocking({
        let path = path.clone();
        move || try_activate_existing_with(&path, Some(ActiveTab::Battery), &NoopFocuser)
    })
    .await;

    assert!(matches!(activated, Ok(Ok(true))));

    let received = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await;
    assert_eq!(
        received.ok().and_then(Result::ok),
        Some(BackendEvent::FocusAndSwitchTab(Some(ActiveTab::Battery)))
    );

    server.abort();
}

#[tokio::test]
async fn mock_backend_client_records_commands_and_pushes_events() {
    let client = MockBackendClient::new();
    let rx = client.events();
    let tx = client.event_sender();

    assert!(client.scan_wifi().is_ok());
    assert!(client.set_wifi_enabled(false).is_ok());
    assert!(client.set_bt_powered(true).is_ok());
    assert!(client.bt_refresh().is_ok());
    assert!(
        client
            .bt_set_audio_profile("24:01:6F:A1:9C:B6".to_owned(), 131_076)
            .is_ok()
    );
    assert!(client.set_power_profile("Performance".to_owned()).is_ok());

    assert_eq!(
        client.recorded_commands(),
        vec![
            BackendCommand::WifiScan,
            BackendCommand::WifiSetEnabled(false),
            BackendCommand::BtSetPowered(true),
            BackendCommand::BtRefresh,
            BackendCommand::BtSetAudioProfile {
                address: "24:01:6F:A1:9C:B6".to_owned(),
                profile_index: 131_076,
            },
            BackendCommand::PowerProfileSet("Performance".to_owned()),
        ]
    );

    let snap = BatterySnapshot {
        metrics: BatteryMetrics {
            present: true,
            percentage: 80.0,
            status: BatteryStatus::Limited,
            time_remaining_secs: None,
            health_percent: Some(83.0),
            energy_full_wh: Some(52.3),
            energy_full_design_wh: Some(63.0),
            cycle_count: Some(373),
            charge_limit_percent: Some(80),
        },
        profiles: PowerProfileState {
            backend: PowerProfileBackendKind::Asusctl,
            active_profile: Some("Performance".to_owned()),
            available_profiles: Vec::new(),
            ac_profile: Some("Performance".to_owned()),
            battery_profile: Some("Balanced".to_owned()),
        },
        switching_profile: None,
        error: None,
    };

    assert!(
        tx.send(BackendEvent::BatteryUpdated(Box::new(snap.clone())))
            .await
            .is_ok()
    );
    assert_eq!(
        rx.recv().await.ok(),
        Some(BackendEvent::BatteryUpdated(Box::new(snap)))
    );
}
