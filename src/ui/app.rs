//! Root GPUI application shell with titles-only sidebar, tab routing, and IPC event loop.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Anchor, AppContext, Context, Entity, FocusHandle, Focusable, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Task, Window, WindowAppearance, anchored, deferred, div, px,
};

use crate::backend::traits::BackendClient;
use crate::cli::ActiveTab;
use crate::config::Config;
use crate::models::BackendEvent;
use crate::ui::audio_view::AudioView;
use crate::ui::battery_view::BatteryView;
use crate::ui::bluetooth_view::BluetoothView;
use crate::ui::components::{ErrorToastEvent, error_toast};
use crate::ui::settings_view::{SettingsChangedEvent, SettingsView};
use crate::ui::theme;
use crate::ui::wifi_view::WifiView;

/// Auto-dismiss duration for floating error toasts.
const TOAST_TTL: Duration = Duration::from_secs(5);
/// Maximum simultaneous visible error toasts.
const MAX_TOASTS: usize = 3;

struct ErrorToast {
    id: u64,
    message: String,
    _dismiss_task: Task<()>,
}

/// Top-level GPUI view hosting the sidebar, active tab view, toast stack, and IPC event loop.
pub struct HyprControlApp<B: BackendClient> {
    _backend: Arc<B>,
    config: Config,
    system_is_dark: bool,
    active_tab: ActiveTab,
    focus_handle: FocusHandle,
    wifi: Entity<WifiView<B>>,
    bluetooth: Entity<BluetoothView<B>>,
    battery: Entity<BatteryView<B>>,
    audio: Entity<AudioView<B>>,
    settings: Entity<SettingsView>,
    toasts: Vec<ErrorToast>,
    next_toast_id: u64,
    last_wifi_error: Option<String>,
    last_bt_error: Option<String>,
    last_battery_error: Option<String>,
    last_audio_error: Option<String>,
    _toast_subs: Vec<Subscription>,
    _appearance_sub: Subscription,
    _event_task: Task<()>,
}

impl<B: BackendClient> Focusable for HyprControlApp<B> {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl<B: BackendClient> HyprControlApp<B> {
    fn window_is_dark(appearance: WindowAppearance) -> bool {
        matches!(
            appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        )
    }

    /// Creates the root application shell and starts consuming backend events.
    pub fn new(
        backend: Arc<B>,
        initial_tab: ActiveTab,
        config: Config,
        config_path: PathBuf,
        config_warning: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let system_is_dark = Self::window_is_dark(window.appearance());
        let resolved = config.appearance.resolve(system_is_dark);
        theme::apply(&config, resolved);

        let wifi = cx.new(|cx| WifiView::new(Arc::clone(&backend), cx));
        let bluetooth = cx.new(|cx| BluetoothView::new(Arc::clone(&backend), cx));
        let battery = cx.new(|_cx| BatteryView::new(Arc::clone(&backend)));
        let audio = cx.new(|_cx| AudioView::new(Arc::clone(&backend)));
        let settings = cx.new(|cx| SettingsView::new(config.clone(), config_path, resolved, cx));
        let focus_handle = cx.focus_handle();

        if initial_tab == ActiveTab::Audio {
            audio.update(cx, |view, cx| view.set_tab_active(true, cx));
        }

        let toast_subs = vec![
            cx.subscribe(&wifi, |this, _view, ErrorToastEvent(msg), cx| {
                this.push_error_toast(msg, cx);
            }),
            cx.subscribe(&bluetooth, |this, _view, ErrorToastEvent(msg), cx| {
                this.push_error_toast(msg, cx);
            }),
            cx.subscribe(&battery, |this, _view, ErrorToastEvent(msg), cx| {
                this.push_error_toast(msg, cx);
            }),
            cx.subscribe(&audio, |this, _view, ErrorToastEvent(msg), cx| {
                this.push_error_toast(msg, cx);
            }),
            cx.subscribe(&settings, |this, _view, ErrorToastEvent(msg), cx| {
                this.push_error_toast(msg, cx);
            }),
            cx.subscribe_in(
                &settings,
                window,
                |this, _view, SettingsChangedEvent(next), window, cx| {
                    this.config = next.clone();
                    let next_resolved = this.config.appearance.resolve(this.system_is_dark);
                    theme::apply(&this.config, next_resolved);
                    this.settings.update(cx, |view, cx| {
                        view.set_resolved_appearance(next_resolved, cx);
                    });
                    window.refresh();
                    cx.notify();
                },
            ),
        ];

        let appearance_sub = cx.observe_window_appearance(window, |this, window, cx| {
            this.system_is_dark = Self::window_is_dark(window.appearance());
            let next_resolved = this.config.appearance.resolve(this.system_is_dark);
            theme::apply(&this.config, next_resolved);
            this.settings.update(cx, |view, cx| {
                view.set_resolved_appearance(next_resolved, cx);
            });
            window.refresh();
            cx.notify();
        });

        let event_rx = backend.events();
        let event_task = cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = event_rx.recv().await {
                let updated = this.update_in(cx, |app, window, cx| {
                    app.handle_backend_event(event, window, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        let mut app = Self {
            _backend: backend,
            config,
            system_is_dark,
            active_tab: initial_tab,
            focus_handle,
            wifi,
            bluetooth,
            battery,
            audio,
            settings,
            toasts: Vec::new(),
            next_toast_id: 0,
            last_wifi_error: None,
            last_bt_error: None,
            last_battery_error: None,
            last_audio_error: None,
            _toast_subs: toast_subs,
            _appearance_sub: appearance_sub,
            _event_task: event_task,
        };

        if let Some(warning) = config_warning {
            app.push_error_toast(&warning, cx);
        }

        app
    }

    fn sync_backend_error(slot: &mut Option<String>, incoming: Option<&str>) -> Option<String> {
        match incoming.map(str::trim).filter(|s| !s.is_empty()) {
            Some(msg) if slot.as_deref() != Some(msg) => {
                *slot = Some(msg.to_owned());
                Some(msg.to_owned())
            }
            Some(_) => None,
            None => {
                *slot = None;
                None
            }
        }
    }

    fn push_error_toast(&mut self, message: &str, cx: &mut Context<Self>) {
        let trimmed = message.trim();
        if trimmed.is_empty() {
            return;
        }
        let message = trimmed.to_owned();
        // CONTEXT: Deduplicate identical messages so repeating errors reset the timer cleanly.
        self.toasts.retain(|t| t.message != message);

        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.wrapping_add(1);

        let timer = cx.background_executor().timer(TOAST_TTL);
        let dismiss_task = cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |app, cx| {
                app.dismiss_toast(id, cx);
            });
        });

        self.toasts.push(ErrorToast {
            id,
            message,
            _dismiss_task: dismiss_task,
        });
        if self.toasts.len() > MAX_TOASTS {
            self.toasts.remove(0);
        }
        cx.notify();
    }

    fn dismiss_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        let before = self.toasts.len();
        self.toasts.retain(|t| t.id != id);
        if self.toasts.len() != before {
            cx.notify();
        }
    }

    fn handle_backend_event(
        &mut self,
        event: BackendEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BackendEvent::FocusAndSwitchTab(tab) => {
                if let Some(next_tab) = tab {
                    self.switch_tab(next_tab, cx);
                }
                window.activate_window();
                cx.notify();
            }
            BackendEvent::WifiUpdated(snapshot) => {
                if let Some(msg) =
                    Self::sync_backend_error(&mut self.last_wifi_error, snapshot.error.as_deref())
                {
                    self.push_error_toast(&msg, cx);
                }
                self.wifi.update(cx, |view, cx| {
                    view.apply_snapshot(*snapshot, cx);
                });
            }
            BackendEvent::BtUpdated(snapshot) => {
                if let Some(msg) =
                    Self::sync_backend_error(&mut self.last_bt_error, snapshot.error.as_deref())
                {
                    self.push_error_toast(&msg, cx);
                }
                self.bluetooth.update(cx, |view, cx| {
                    view.apply_snapshot(*snapshot, cx);
                });
            }
            BackendEvent::BtPairingPrompt(request) => {
                self.active_tab = ActiveTab::Bluetooth;
                self.bluetooth.update(cx, |view, cx| {
                    view.set_pairing_request(request.map(|r| *r), window, cx);
                });
                window.activate_window();
                cx.notify();
            }
            BackendEvent::BatteryUpdated(snapshot) => {
                if let Some(msg) = Self::sync_backend_error(
                    &mut self.last_battery_error,
                    snapshot.error.as_deref(),
                ) {
                    self.push_error_toast(&msg, cx);
                }
                self.battery.update(cx, |view, cx| {
                    view.apply_snapshot(*snapshot, cx);
                });
            }
            BackendEvent::AudioUpdated(snapshot) => {
                if let Some(msg) =
                    Self::sync_backend_error(&mut self.last_audio_error, snapshot.error.as_deref())
                {
                    self.push_error_toast(&msg, cx);
                }
                self.audio.update(cx, |view, cx| {
                    view.apply_snapshot(*snapshot, cx);
                });
            }
            BackendEvent::AudioLevelsUpdated(levels) => {
                if self.active_tab == ActiveTab::Audio {
                    self.audio.update(cx, |view, cx| {
                        view.apply_levels(*levels, cx);
                    });
                }
            }
        }
    }

    fn switch_tab(&mut self, tab: ActiveTab, cx: &mut Context<Self>) {
        if self.active_tab != tab {
            let was_audio = self.active_tab == ActiveTab::Audio;
            self.active_tab = tab;
            if was_audio && tab != ActiveTab::Audio {
                self.audio
                    .update(cx, |view, cx| view.set_tab_active(false, cx));
            }
            match tab {
                ActiveTab::Wifi => self.wifi.update(cx, WifiView::trigger_refresh),
                ActiveTab::Bluetooth => {
                    self.bluetooth
                        .update(cx, BluetoothView::trigger_audio_refresh);
                }
                ActiveTab::Battery | ActiveTab::Settings => {}
                ActiveTab::Audio => {
                    self.audio
                        .update(cx, |view, cx| view.set_tab_active(true, cx));
                }
            }
            cx.notify();
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;

        if mods.control && key.eq_ignore_ascii_case("q") {
            cx.quit();
            return;
        }
        if mods.control && key.eq_ignore_ascii_case("r") {
            match self.active_tab {
                ActiveTab::Wifi => self.wifi.update(cx, WifiView::trigger_refresh),
                ActiveTab::Bluetooth => self.bluetooth.update(cx, BluetoothView::trigger_refresh),
                ActiveTab::Battery => self.battery.update(cx, BatteryView::trigger_refresh),
                ActiveTab::Audio => self.audio.update(cx, AudioView::trigger_refresh),
                ActiveTab::Settings => {}
            }
            return;
        }
        if key == "escape" {
            let dismissed = match self.active_tab {
                ActiveTab::Wifi => {
                    let open = self.wifi.read(cx).has_open_overlay();
                    if open {
                        self.wifi.update(cx, WifiView::dismiss_overlay);
                    }
                    open
                }
                ActiveTab::Bluetooth => {
                    let open = self.bluetooth.read(cx).has_open_overlay();
                    if open {
                        self.bluetooth.update(cx, BluetoothView::dismiss_overlay);
                    }
                    open
                }
                ActiveTab::Battery => false,
                ActiveTab::Audio => {
                    let open = self.audio.read(cx).has_open_overlay();
                    if open {
                        self.audio.update(cx, AudioView::dismiss_overlay);
                    }
                    open
                }
                ActiveTab::Settings => {
                    let open = self.settings.read(cx).has_open_overlay();
                    if open {
                        self.settings.update(cx, SettingsView::dismiss_overlay);
                    }
                    open
                }
            };
            if !dismissed {
                cx.quit();
            }
            return;
        }
        if !mods.control && !mods.alt && !mods.platform {
            for tab in ActiveTab::ALL {
                if key.len() == 1 && key.starts_with(tab.shortcut_key()) {
                    self.switch_tab(tab, cx);
                    return;
                }
            }
        }
    }

    fn render_nav_item(
        &self,
        idx: usize,
        tab: ActiveTab,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_active = self.active_tab == tab;
        let mut item = div()
            .id(("sidebar-nav", idx))
            .relative()
            .w_full()
            .min_h(px(34.0))
            .py(px(6.0))
            .px(px(12.0))
            .flex()
            .flex_row()
            .items_center()
            .rounded_none()
            .cursor_pointer()
            .bg(if is_active {
                theme::surface_active()
            } else {
                theme::surface()
            })
            .text_size(theme::text_px(11.0))
            .font_weight(if is_active {
                FontWeight::BOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if is_active {
                theme::fg()
            } else {
                theme::fg_muted()
            })
            .on_click(cx.listener(move |this, _evt, _window, cx| {
                this.switch_tab(tab, cx);
            }));

        if is_active {
            item = item.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.0))
                    .bg(theme::accent()),
            );
        }

        // CONTEXT: Finalized spec keeps sidebar nav items title-only (no numbers, dots, or hints).
        item.child(tab.label())
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut nav = div().w_full().flex().flex_col().gap(px(4.0));
        for (idx, tab) in ActiveTab::PRIMARY.into_iter().enumerate() {
            nav = nav.child(self.render_nav_item(idx, tab, cx));
        }

        div()
            .w(px(176.0))
            .h_full()
            .flex_shrink_0()
            .bg(theme::surface())
            .border_r_1()
            .border_color(theme::border())
            .pt(px(18.0))
            .pb(px(12.0))
            .px(px(12.0))
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(theme::text_px(11.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::accent())
                            .child("HYPRCONTROL"),
                    )
                    .child(
                        div()
                            .text_size(theme::text_px(9.0))
                            .text_color(theme::fg_muted())
                            .child("wayland · hyprland"),
                    ),
            )
            .child(nav)
            .child(div().flex_1())
            .child(
                div()
                    .w_full()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(theme::border())
                    .child(self.render_nav_item(ActiveTab::PRIMARY.len(), ActiveTab::Settings, cx)),
            )
    }
}

impl<B: BackendClient> Render for HyprControlApp<B> {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.active_tab {
            ActiveTab::Wifi => self.wifi.clone().into_any_element(),
            ActiveTab::Bluetooth => self.bluetooth.clone().into_any_element(),
            ActiveTab::Battery => self.battery.clone().into_any_element(),
            ActiveTab::Audio => self.audio.clone().into_any_element(),
            ActiveTab::Settings => self.settings.clone().into_any_element(),
        };

        let mut root = div()
            .id("hyprcontrol-root")
            .relative()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .bg(theme::bg())
            .font_family(SharedString::from(self.config.font_family.clone()))
            .flex()
            .flex_row()
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px(px(20.0))
                    .py(px(18.0))
                    .child(content),
            );

        if !self.toasts.is_empty() {
            let mut stack = div().flex().flex_col().items_end().gap(px(8.0));
            for toast in &self.toasts {
                let id = toast.id;
                stack = stack.child(error_toast(
                    ("error-toast", usize::try_from(id).unwrap_or(0)),
                    ("error-toast-close", usize::try_from(id).unwrap_or(0)),
                    toast.message.clone(),
                    cx.listener(move |this, _evt, _window, cx| {
                        this.dismiss_toast(id, cx);
                    }),
                ));
            }
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(16.0))
                    .right(px(16.0))
                    .size_0()
                    .child(
                        deferred(anchored().anchor(Anchor::BottomRight).child(stack))
                            .with_priority(10),
                    ),
            );
        }

        root
    }
}

#[cfg(test)]
mod tests {
    mod toast_error_sync {
        use crate::backend::traits::MockBackendClient;
        use crate::ui::app::HyprControlApp;

        #[test]
        fn emits_once_per_distinct_error_and_resets_after_clear() {
            let mut last = None;

            assert_eq!(
                HyprControlApp::<MockBackendClient>::sync_backend_error(
                    &mut last,
                    Some("connection failed")
                ),
                Some("connection failed".to_owned())
            );
            assert_eq!(
                HyprControlApp::<MockBackendClient>::sync_backend_error(
                    &mut last,
                    Some("connection failed")
                ),
                None
            );
            assert_eq!(
                HyprControlApp::<MockBackendClient>::sync_backend_error(&mut last, None),
                None
            );
            assert_eq!(
                HyprControlApp::<MockBackendClient>::sync_backend_error(
                    &mut last,
                    Some("connection failed")
                ),
                Some("connection failed".to_owned())
            );
        }
    }
}
