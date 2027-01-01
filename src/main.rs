//! Binary entrypoint for `hyprcontrol`.

use clap::Parser;
use gpui::{
    App, AppContext, Bounds, Focusable, WindowBounds, WindowDecorations, WindowOptions, px, size,
};
use tracing_subscriber::EnvFilter;

use hyprcontrol::backend::BackendHandle;
use hyprcontrol::cli::{ActiveTab, CliArgs};
use hyprcontrol::config;
use hyprcontrol::ipc;
use hyprcontrol::ui::app::HyprControlApp;
use hyprcontrol::ui::assets::EmbeddedAssets;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let args = CliArgs::parse();

    if ipc::try_activate_existing(args.tab)? {
        return Ok(());
    }

    let (_backend_handle, backend) = BackendHandle::start()?;
    let initial_tab = args.tab.unwrap_or(ActiveTab::Wifi);
    let config_path = config::config_path();
    let (initial_config, config_warning) = config::load_config_from(&config_path);

    gpui_platform::application()
        .with_assets(EmbeddedAssets)
        .run(move |cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(760.0), px(540.0)), cx);
            let options = WindowOptions {
                app_id: Some("hyprcontrol".to_owned()),
                window_decorations: Some(WindowDecorations::Server),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(620.0), px(440.0))),
                focus: true,
                show: true,
                ..Default::default()
            };

            let open_task = cx.open_window(options, move |window, cx| {
                let view = cx.new(|cx| {
                    HyprControlApp::new(
                        backend,
                        initial_tab,
                        initial_config,
                        config_path,
                        config_warning,
                        window,
                        cx,
                    )
                });
                let handle = view.read(cx).focus_handle(cx);
                handle.focus(window, cx);
                view
            });
            cx.spawn(async move |cx| {
                if let Err(err) = open_task.await {
                    tracing::error!(error = %err, "failed to open HyprControl window");
                    cx.update(|app| app.quit());
                }
            })
            .detach();
        });

    Ok(())
}
