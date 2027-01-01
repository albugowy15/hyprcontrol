//! Bluetooth tab view matching Figma frames `8:255` and `8:565`.

use std::sync::Arc;

use gpui::{
    Anchor, AnyElement, AppContext, Context, Entity, EventEmitter, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, anchored, deferred, div, point, px,
};

use crate::backend::traits::BackendClient;
use crate::models::{
    BluetoothAudioProfile, BluetoothDeviceItem, BluetoothSnapshot, PairingDecision,
    PairingPromptKind, PairingRequest, filter_bluetooth_devices,
};
use crate::ui::assets::{
    ICON_BLUETOOTH, ICON_CLOSE, ICON_HEADPHONES, ICON_TRASH, bluetooth_device_icon, icon_svg,
};
use crate::ui::components::{
    BadgeTone, ButtonVariant, ButtonWidth, ErrorToastEvent, ToggleState, action_button, badge,
    confirm_danger_modal, empty_state, modal_scrim, section_header, split_button, toggle_switch,
};
use crate::ui::text_input::{TextInput, TextInputEvent};
use crate::ui::theme;

#[derive(Clone, Debug)]
struct ConfirmRemoveDevice {
    name: String,
    address: String,
}

/// Interactive GPUI view for `BlueZ` Bluetooth adapter, device list, and pairing prompts.
pub struct BluetoothView<B: BackendClient> {
    backend: Arc<B>,
    snapshot: BluetoothSnapshot,
    show_unnamed: bool,
    open_menu_address: Option<String>,
    pairing_request: Option<PairingRequest>,
    confirm_remove: Option<ConfirmRemoveDevice>,
    audio_profile_device_address: Option<String>,
    switching_profile_index: Option<u32>,
    pairing_input: Entity<TextInput>,
    _input_sub: Subscription,
}

impl<B: BackendClient> EventEmitter<ErrorToastEvent> for BluetoothView<B> {}

impl<B: BackendClient> BluetoothView<B> {
    /// Creates a new [`BluetoothView`] bound to `backend`.
    #[must_use]
    pub fn new(backend: Arc<B>, cx: &mut Context<Self>) -> Self {
        let pairing_input = cx.new(|cx| TextInput::new("Enter code", false, false, cx));
        let input_sub = cx.subscribe(&pairing_input, |this, _input, event, cx| match event {
            TextInputEvent::Submit(value) => {
                this.submit_pairing_input(value.clone(), cx);
            }
            TextInputEvent::Cancel => {
                this.reject_pairing(cx);
            }
            TextInputEvent::Changed(_) => {}
        });

        Self {
            backend,
            snapshot: BluetoothSnapshot::default(),
            show_unnamed: false,
            open_menu_address: None,
            pairing_request: None,
            confirm_remove: None,
            audio_profile_device_address: None,
            switching_profile_index: None,
            pairing_input,
            _input_sub: input_sub,
        }
    }

    /// Replaces the displayed Bluetooth snapshot.
    pub fn apply_snapshot(&mut self, snapshot: BluetoothSnapshot, cx: &mut Context<Self>) {
        self.snapshot = snapshot;
        if self.snapshot.busy_address.is_none() {
            self.switching_profile_index = None;
        }
        if let Some(addr) = self.open_menu_address.as_deref() {
            let still_connected = self
                .snapshot
                .devices
                .iter()
                .any(|d| d.address == addr && d.connected);
            if !still_connected {
                self.open_menu_address = None;
            }
        }
        if let Some(addr) = self.audio_profile_device_address.as_deref() {
            let still_available = self
                .snapshot
                .devices
                .iter()
                .any(|d| d.address == addr && d.connected && d.audio.is_some());
            if !still_available {
                self.audio_profile_device_address = None;
                self.switching_profile_index = None;
            }
        }
        cx.notify();
    }

    /// Updates or clears the active `BlueZ` pairing modal prompt.
    pub fn set_pairing_request(
        &mut self,
        request: Option<PairingRequest>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(req) = &request {
            match req.kind {
                PairingPromptKind::RequestPinCode => {
                    self.pairing_input.update(cx, |input, cx| {
                        input.reset("Enter PIN code", false, false, cx);
                        input.focus(window, cx);
                    });
                }
                PairingPromptKind::RequestPasskey => {
                    self.pairing_input.update(cx, |input, cx| {
                        input.reset("Enter 6-digit passkey", false, true, cx);
                        input.focus(window, cx);
                    });
                }
                _ => {}
            }
        }
        self.pairing_request = request;
        cx.notify();
    }

    /// Returns `true` if a pairing modal, audio profile modal, remove confirmation dialog, or row dropdown is currently displayed.
    #[must_use]
    pub fn has_open_overlay(&self) -> bool {
        self.pairing_request.is_some()
            || self.audio_profile_device_address.is_some()
            || self.confirm_remove.is_some()
            || self.open_menu_address.is_some()
    }

    /// Dismisses the topmost open modal or row dropdown menu.
    pub fn dismiss_overlay(&mut self, cx: &mut Context<Self>) {
        if self.confirm_remove.is_some() {
            self.confirm_remove = None;
            cx.notify();
        } else if self.audio_profile_device_address.is_some() {
            self.audio_profile_device_address = None;
            self.switching_profile_index = None;
            cx.notify();
        } else if self.pairing_request.is_some() {
            self.reject_pairing(cx);
        } else if self.open_menu_address.is_some() {
            self.open_menu_address = None;
            cx.notify();
        }
    }

    /// Refreshes Bluetooth state and `WirePlumber` audio profiles without starting a discovery scan.
    pub fn trigger_audio_refresh(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = self.backend.bt_refresh() {
            cx.emit(ErrorToastEvent(err.to_string()));
        }
    }

    /// Refreshes Bluetooth audio profiles and starts discovery scan (bound to `Ctrl+R`).
    pub fn trigger_refresh(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.adapter.powered {
            if let Err(err) = self.backend.bt_refresh() {
                cx.emit(ErrorToastEvent(err.to_string()));
            }
            if !self.snapshot.adapter.discovering
                && let Err(err) = self.backend.set_bt_scanning(true)
            {
                cx.emit(ErrorToastEvent(err.to_string()));
            }
        }
    }

    fn reply_pairing(&mut self, decision: PairingDecision, cx: &mut Context<Self>) {
        if let Some(req) = self.pairing_request.take() {
            if req.id != 0
                && let Err(err) = self.backend.bt_pairing_reply(req.id, decision)
            {
                cx.emit(ErrorToastEvent(err.to_string()));
            }
            cx.notify();
        }
    }

    fn reject_pairing(&mut self, cx: &mut Context<Self>) {
        self.reply_pairing(PairingDecision::Reject, cx);
    }

    fn submit_pairing_input(&mut self, value: String, cx: &mut Context<Self>) {
        let Some(req) = &self.pairing_request else {
            return;
        };
        let decision = match req.kind {
            PairingPromptKind::RequestPinCode => PairingDecision::PinCode(value),
            PairingPromptKind::RequestPasskey => {
                if let Ok(pk) = value.parse::<u32>() {
                    PairingDecision::Passkey(pk)
                } else {
                    cx.emit(ErrorToastEvent(
                        "Passkey must be numeric digits.".to_owned(),
                    ));
                    return;
                }
            }
            _ => PairingDecision::Accept,
        };
        self.reply_pairing(decision, cx);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "GPUI header bar builder keeps title, discoverable, scan, and power toggle cohesive"
    )]
    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let adapter = &self.snapshot.adapter;
        let powered = adapter.powered;
        let discoverable = adapter.discoverable;
        let discovering = adapter.discovering;

        let disc_btn = action_button(
            "bt-discoverable-btn",
            "Discoverable",
            if discoverable {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Ghost
            },
            ButtonWidth::Auto,
            !powered,
            cx.listener(move |this, _evt, _window, cx| {
                if let Err(err) = this.backend.set_bt_discoverable(!discoverable) {
                    cx.emit(ErrorToastEvent(err.to_string()));
                }
            }),
        );

        let scan_btn = div()
            .id("bt-scan-btn")
            .w(px(80.0))
            .px(px(10.0))
            .py(px(5.0))
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(if discovering {
                theme::border_active()
            } else {
                theme::border()
            })
            .bg(theme::surface_elevated())
            .text_color(if discovering {
                theme::accent()
            } else {
                theme::fg()
            })
            .text_size(theme::text_px(10.0))
            .font_weight(FontWeight::MEDIUM)
            .rounded_none()
            .whitespace_nowrap()
            .map(|el| {
                if powered {
                    el.cursor_pointer()
                        .on_click(cx.listener(move |this, _evt, _window, cx| {
                            if let Err(err) = this.backend.set_bt_scanning(!discovering) {
                                cx.emit(ErrorToastEvent(err.to_string()));
                            }
                        }))
                } else {
                    el.opacity(0.45)
                }
            })
            .child(if discovering { "Stop Scan" } else { "Scan" });

        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon_svg(ICON_BLUETOOTH, 16.0, theme::accent()))
                    .child(
                        div()
                            .text_size(theme::text_px(14.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::fg())
                            .child("Bluetooth"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(disc_btn)
                    .child(scan_btn)
                    .child(toggle_switch(
                        "bt-power-toggle",
                        if powered {
                            ToggleState::On
                        } else {
                            ToggleState::Off
                        },
                        !adapter.present,
                        cx.listener(move |this, _evt, _window, cx| {
                            if let Err(err) = this.backend.set_bt_powered(!powered) {
                                cx.emit(ErrorToastEvent(err.to_string()));
                            }
                        }),
                    )),
            )
            .into_any_element()
    }

    fn render_adapter_strip(&self) -> AnyElement {
        let adapter = &self.snapshot.adapter;
        let label = if adapter.present {
            format!("{} · {}", adapter.alias, adapter.address)
        } else {
            "No Bluetooth adapter detected".to_owned()
        };

        let mut strip = div()
            .w_full()
            .px(px(10.0))
            .py(px(6.0))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .rounded_none()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(theme::text_px(9.0))
                    .text_color(theme::fg_muted())
                    .child(label),
            );

        if adapter.discovering {
            let scan_text = adapter
                .scan_remaining_secs
                .map_or_else(|| "Scanning…".to_owned(), |s| format!("Scanning ({s}s)"));
            strip = strip.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().size(px(6.0)).bg(theme::accent()).rounded_none())
                    .child(
                        div()
                            .text_size(theme::text_px(9.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::accent())
                            .child(scan_text),
                    ),
            );
        }

        strip.into_any_element()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "connected device split button keeps Disconnect action and anchored dropdown cohesive"
    )]
    fn render_connected_actions(
        &self,
        group: &'static str,
        index: usize,
        dev: &BluetoothDeviceItem,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let addr_disc = dev.address.clone();
        let addr_menu = dev.address.clone();
        let addr_remove = dev.address.clone();
        let name_remove = dev.display_name().to_owned();
        let has_audio = dev.audio.is_some();
        let menu_open = self.open_menu_address.as_deref() == Some(dev.address.as_str());

        let mut trigger_wrap = div().relative().flex_shrink_0().child(split_button(
            SharedString::from(format!("bt-disc-{group}-{index}")),
            SharedString::from(format!("bt-more-{group}-{index}")),
            if busy { "…" } else { "Disconnect" },
            ButtonVariant::Danger,
            busy,
            cx.listener(move |this, _evt, _window, cx| {
                this.open_menu_address = None;
                if let Err(err) = this.backend.bt_disconnect(addr_disc.clone()) {
                    cx.emit(ErrorToastEvent(err.to_string()));
                }
            }),
            cx.listener(move |this, _evt, _window, cx| {
                cx.stop_propagation();
                if this.open_menu_address.as_deref() == Some(addr_menu.as_str()) {
                    this.open_menu_address = None;
                } else {
                    this.open_menu_address = Some(addr_menu.clone());
                }
                cx.notify();
            }),
        ));

        if menu_open {
            let mut menu = div()
                .id(SharedString::from(format!(
                    "bt-row-dropdown-{group}-{index}"
                )))
                .occlude()
                .w(px(156.0))
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .shadow_md()
                .rounded_none()
                .flex()
                .flex_col()
                .on_mouse_down_out(cx.listener(|this, _evt, _window, cx| {
                    this.open_menu_address = None;
                    cx.stop_propagation();
                    cx.notify();
                }));

            if has_audio {
                let addr_profile = dev.address.clone();
                menu = menu
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "bt-menu-profile-{group}-{index}"
                            )))
                            .px(px(10.0))
                            .py(px(7.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .text_size(theme::text_px(10.0))
                            .text_color(theme::fg())
                            .on_click(cx.listener(move |this, _evt, _window, cx| {
                                this.open_menu_address = None;
                                this.audio_profile_device_address = Some(addr_profile.clone());
                                if let Err(err) = this.backend.bt_refresh() {
                                    cx.emit(ErrorToastEvent(err.to_string()));
                                }
                                cx.notify();
                            }))
                            .child(icon_svg(ICON_HEADPHONES, 12.0, theme::fg_muted()))
                            .child("Change Profile"),
                    )
                    .child(div().w_full().h(px(1.0)).bg(theme::border()));
            }

            menu = menu.child(
                div()
                    .id(SharedString::from(format!(
                        "bt-menu-remove-{group}-{index}"
                    )))
                    .px(px(10.0))
                    .py(px(7.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .text_size(theme::text_px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::danger())
                    .on_click(cx.listener(move |this, _evt, _window, cx| {
                        this.open_menu_address = None;
                        this.confirm_remove = Some(ConfirmRemoveDevice {
                            name: name_remove.clone(),
                            address: addr_remove.clone(),
                        });
                        cx.notify();
                    }))
                    .child(icon_svg(ICON_TRASH, 12.0, theme::danger()))
                    .child("Remove"),
            );

            trigger_wrap = trigger_wrap.child(
                div().absolute().right_0().bottom_0().size_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .offset(point(px(0.0), px(4.0)))
                            .snap_to_window_with_margin(px(8.0))
                            .child(menu),
                    )
                    .with_priority(1),
                ),
            );
        }

        trigger_wrap.into_any_element()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "GPUI device row builder keeps status tint, battery badge, and action variants together"
    )]
    fn render_device_row(
        &self,
        group: &'static str,
        index: usize,
        dev: &BluetoothDeviceItem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self
            .snapshot
            .busy_address
            .as_deref()
            .is_some_and(|addr| addr == dev.address);
        let icon_path = bluetooth_device_icon(dev.icon.as_deref());
        let addr_primary = dev.address.clone();
        let addr_remove = dev.address.clone();
        let name_remove = dev.display_name().to_owned();

        let (row_bg, row_border, icon_color) = if dev.connected {
            (
                theme::surface_active(),
                theme::border_active(),
                theme::accent(),
            )
        } else {
            (theme::surface(), theme::border(), theme::fg_muted())
        };

        let mut title_row = div()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(icon_svg(icon_path, 14.0, icon_color))
            .child(
                div()
                    .min_w_0()
                    .text_size(theme::text_px(11.0))
                    .font_weight(if dev.connected {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(theme::fg())
                    .truncate()
                    .child(dev.display_name().to_owned()),
            );

        if let Some(pct) = dev.battery_percent {
            title_row = title_row.child(badge(format!("{pct}%"), BadgeTone::Accent));
        }

        let mut left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(title_row);

        if dev.connected
            && let Some(active_profile) = dev.audio.as_ref().and_then(|a| a.active_profile())
        {
            left = left.child(
                div()
                    .min_w_0()
                    .pl(px(22.0))
                    .text_size(theme::text_px(9.0))
                    .text_color(theme::fg_muted())
                    .truncate()
                    .child(active_profile.description.clone()),
            );
        }

        let mut actions = div().flex().flex_row().items_center().gap(px(6.0));
        if dev.connected {
            actions = actions.child(self.render_connected_actions(group, index, dev, busy, cx));
        } else if dev.paired {
            actions = actions
                .child(action_button(
                    SharedString::from(format!("bt-conn-{group}-{index}")),
                    if busy { "…" } else { "Connect" },
                    ButtonVariant::Secondary,
                    ButtonWidth::Auto,
                    busy,
                    cx.listener(move |this, _evt, _window, cx| {
                        if let Err(err) = this.backend.bt_connect(addr_primary.clone()) {
                            cx.emit(ErrorToastEvent(err.to_string()));
                        }
                    }),
                ))
                .child(action_button(
                    SharedString::from(format!("bt-rm-{group}-{index}")),
                    "Remove",
                    ButtonVariant::Danger,
                    ButtonWidth::Auto,
                    busy,
                    cx.listener(move |this, _evt, _window, cx| {
                        this.confirm_remove = Some(ConfirmRemoveDevice {
                            name: name_remove.clone(),
                            address: addr_remove.clone(),
                        });
                        cx.notify();
                    }),
                ));
        } else {
            actions = actions.child(action_button(
                SharedString::from(format!("bt-pair-{group}-{index}")),
                if busy { "Pairing…" } else { "Pair & Connect" },
                if index == 0 {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                },
                ButtonWidth::Auto,
                busy,
                cx.listener(move |this, _evt, _window, cx| {
                    if let Err(err) = this.backend.bt_pair_and_connect(addr_primary.clone()) {
                        cx.emit(ErrorToastEvent(err.to_string()));
                    }
                }),
            ));
        }

        div()
            .w_full()
            .px(px(12.0))
            .py(px(9.0))
            .bg(row_bg)
            .border_1()
            .border_color(row_border)
            .rounded_none()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(left)
            .child(actions)
            .into_any_element()
    }

    fn render_audio_profile_row(
        index: usize,
        device_address: &str,
        profile: &BluetoothAudioProfile,
        switching_index: Option<u32>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_switching = switching_index == Some(profile.index);
        let (row_bg, row_border, border_w) = if profile.active {
            (theme::surface_active(), theme::border_active(), px(1.5))
        } else if profile.available {
            (theme::surface_elevated(), theme::border(), px(1.0))
        } else {
            (theme::surface(), theme::border(), px(1.0))
        };

        let radio = div()
            .size(px(8.0))
            .flex_shrink_0()
            .border_1()
            .border_color(if profile.active {
                theme::border_active()
            } else {
                theme::border()
            })
            .bg(if profile.active {
                theme::accent()
            } else {
                theme::bg()
            })
            .rounded_none();

        let status_badge = if is_switching {
            Some(badge("…", BadgeTone::Muted))
        } else if !profile.available {
            Some(badge("UNAVAILABLE", BadgeTone::Muted))
        } else {
            None
        };

        let mut row = div()
            .id(("bt-audio-profile-option", index))
            .w_full()
            .px(px(10.0))
            .py(px(8.0))
            .bg(row_bg)
            .border(border_w)
            .border_color(row_border)
            .rounded_none()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(radio)
                    .child(
                        div()
                            .min_w_0()
                            .text_size(theme::text_px(10.0))
                            .font_weight(if profile.active {
                                FontWeight::BOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(theme::fg())
                            .child(profile.description.clone()),
                    ),
            );

        if let Some(el) = status_badge {
            row = row.child(el);
        }

        if !profile.available {
            row = row.opacity(0.45);
        } else if !profile.active && !busy {
            let addr = device_address.to_owned();
            let profile_index = profile.index;
            row = row
                .cursor_pointer()
                .on_click(cx.listener(move |this, _evt, _window, cx| {
                    this.switching_profile_index = Some(profile_index);
                    if let Err(err) = this
                        .backend
                        .bt_set_audio_profile(addr.clone(), profile_index)
                    {
                        this.switching_profile_index = None;
                        cx.emit(ErrorToastEvent(err.to_string()));
                    }
                    cx.notify();
                }));
        } else if busy && !is_switching {
            row = row.opacity(0.6);
        }

        row.into_any_element()
    }

    fn render_audio_profile_modal(
        &self,
        dev: &BluetoothDeviceItem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self
            .snapshot
            .busy_address
            .as_deref()
            .is_some_and(|addr| addr == dev.address);
        let switching_index = if busy {
            self.switching_profile_index
        } else {
            None
        };

        let mut list = div()
            .id("bt-audio-profile-list")
            .w_full()
            .max_h(px(280.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(6.0));

        if let Some(audio) = &dev.audio {
            for (idx, profile) in audio.profiles.iter().enumerate() {
                list = list.child(Self::render_audio_profile_row(
                    idx,
                    &dev.address,
                    profile,
                    switching_index,
                    busy,
                    cx,
                ));
            }
        }

        modal_scrim(
            "bt-audio-profile-scrim",
            div()
                .w(px(420.0))
                .p(px(18.0))
                .bg(theme::surface())
                .border(px(1.5))
                .border_color(theme::border_active())
                .rounded_none()
                .occlude()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(theme::text_px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::fg())
                                .child("AUDIO PROFILE"),
                        )
                        .child(
                            div()
                                .id("bt-audio-profile-close")
                                .cursor_pointer()
                                .p(px(2.0))
                                .on_click(cx.listener(|this, _evt, _window, cx| {
                                    this.audio_profile_device_address = None;
                                    this.switching_profile_index = None;
                                    cx.notify();
                                }))
                                .child(icon_svg(ICON_CLOSE, 13.0, theme::fg_muted())),
                        ),
                )
                .child(
                    div()
                        .text_size(theme::text_px(10.0))
                        .text_color(theme::fg_muted())
                        .truncate()
                        .child(format!("{} · {}", dev.display_name(), dev.address)),
                )
                .child(list),
        )
        .into_any_element()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "handles all six BlueZ pairing prompt modal layouts in one cohesive match"
    )]
    fn render_pairing_modal(&self, req: &PairingRequest, cx: &mut Context<Self>) -> AnyElement {
        let (title, body, footer): (&'static str, AnyElement, AnyElement) = match &req.kind {
            PairingPromptKind::ConfirmPasskey { passkey } => {
                let formatted = format!("{passkey:06}");
                let spaced: String =
                    formatted
                        .chars()
                        .enumerate()
                        .fold(String::new(), |mut acc, (i, ch)| {
                            if i > 0 {
                                acc.push(' ');
                            }
                            acc.push(ch);
                            acc
                        });
                (
                    "CONFIRM PAIRING PASSKEY",
                    div()
                        .w_full()
                        .py(px(14.0))
                        .bg(theme::bg())
                        .border_1()
                        .border_color(theme::border())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(theme::text_px(22.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::accent())
                        .child(spaced)
                        .into_any_element(),
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(action_button(
                            "bt-pair-reject",
                            "Reject",
                            ButtonVariant::Danger,
                            ButtonWidth::Fill,
                            false,
                            cx.listener(|this, _evt, _window, cx| {
                                this.reject_pairing(cx);
                            }),
                        ))
                        .child(action_button(
                            "bt-pair-confirm",
                            "Confirm & Pair",
                            ButtonVariant::Primary,
                            ButtonWidth::Fill,
                            false,
                            cx.listener(|this, _evt, _window, cx| {
                                this.reply_pairing(PairingDecision::Accept, cx);
                            }),
                        ))
                        .into_any_element(),
                )
            }
            PairingPromptKind::Authorize => (
                "AUTHORIZE PAIRING",
                div()
                    .text_size(theme::text_px(10.0))
                    .text_color(theme::fg_muted())
                    .child("Allow this device to pair and connect?")
                    .into_any_element(),
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(action_button(
                        "bt-auth-reject",
                        "Reject",
                        ButtonVariant::Danger,
                        ButtonWidth::Fill,
                        false,
                        cx.listener(|this, _evt, _window, cx| {
                            this.reject_pairing(cx);
                        }),
                    ))
                    .child(action_button(
                        "bt-auth-accept",
                        "Authorize",
                        ButtonVariant::Primary,
                        ButtonWidth::Fill,
                        false,
                        cx.listener(|this, _evt, _window, cx| {
                            this.reply_pairing(PairingDecision::Accept, cx);
                        }),
                    ))
                    .into_any_element(),
            ),
            PairingPromptKind::RequestPinCode | PairingPromptKind::RequestPasskey => {
                let heading = if matches!(req.kind, PairingPromptKind::RequestPinCode) {
                    "ENTER PAIRING PIN"
                } else {
                    "ENTER PAIRING PASSKEY"
                };
                (
                    heading,
                    self.pairing_input.clone().into_any_element(),
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(action_button(
                            "bt-input-reject",
                            "Reject",
                            ButtonVariant::Danger,
                            ButtonWidth::Fill,
                            false,
                            cx.listener(|this, _evt, _window, cx| {
                                this.reject_pairing(cx);
                            }),
                        ))
                        .child(action_button(
                            "bt-input-submit",
                            "Submit",
                            ButtonVariant::Primary,
                            ButtonWidth::Fill,
                            false,
                            cx.listener(|this, _evt, _window, cx| {
                                let val = this.pairing_input.read(cx).value().to_owned();
                                this.submit_pairing_input(val, cx);
                            }),
                        ))
                        .into_any_element(),
                )
            }
            PairingPromptKind::DisplayPasskey { passkey, .. } => (
                "PAIRING PASSKEY",
                div()
                    .w_full()
                    .py(px(14.0))
                    .bg(theme::bg())
                    .border_1()
                    .border_color(theme::border())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(theme::text_px(22.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::accent())
                    .child(format!("{passkey:06}"))
                    .into_any_element(),
                action_button(
                    "bt-disp-cancel",
                    "Cancel",
                    ButtonVariant::Secondary,
                    ButtonWidth::Fill,
                    false,
                    cx.listener(|this, _evt, _window, cx| {
                        this.reject_pairing(cx);
                    }),
                )
                .into_any_element(),
            ),
            PairingPromptKind::DisplayPinCode { pincode } => (
                "PAIRING PIN CODE",
                div()
                    .w_full()
                    .py(px(14.0))
                    .bg(theme::bg())
                    .border_1()
                    .border_color(theme::border())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(theme::text_px(22.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::accent())
                    .child(pincode.clone())
                    .into_any_element(),
                action_button(
                    "bt-pin-cancel",
                    "Cancel",
                    ButtonVariant::Secondary,
                    ButtonWidth::Fill,
                    false,
                    cx.listener(|this, _evt, _window, cx| {
                        this.reject_pairing(cx);
                    }),
                )
                .into_any_element(),
            ),
        };

        modal_scrim(
            "bt-pairing-scrim",
            div()
                .w(px(380.0))
                .p(px(18.0))
                .bg(theme::surface())
                .border(px(1.5))
                .border_color(theme::border_active())
                .rounded_none()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(theme::text_px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::fg())
                        .child(title),
                )
                .child(
                    div()
                        .text_size(theme::text_px(10.0))
                        .text_color(theme::fg_muted())
                        .child(format!("{} · {}", req.device_name, req.device_address)),
                )
                .child(body)
                .child(footer),
        )
        .into_any_element()
    }
}

trait MapExt: Sized {
    fn map<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}

impl<T> MapExt for T {}

impl<B: BackendClient> Render for BluetoothView<B> {
    #[expect(
        clippy::too_many_lines,
        reason = "GPUI render method composes header, adapter strip, grouped device sections, and modal"
    )]
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let filtered: Vec<BluetoothDeviceItem> =
            filter_bluetooth_devices(&self.snapshot.devices, self.show_unnamed)
                .cloned()
                .collect();
        let connected: Vec<&BluetoothDeviceItem> =
            filtered.iter().filter(|d| d.connected).collect();
        let paired: Vec<&BluetoothDeviceItem> = filtered
            .iter()
            .filter(|d| d.paired && !d.connected)
            .collect();
        let available: Vec<&BluetoothDeviceItem> = filtered
            .iter()
            .filter(|d| !d.paired && !d.connected)
            .collect();

        let mut root = div()
            .relative()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.render_header(cx))
            .child(self.render_adapter_strip());

        if self.snapshot.adapter.powered {
            let mut scroll = div()
                .id("bt-device-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(12.0));

            if !connected.is_empty() {
                let mut sec = div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(section_header("CONNECTED", None));
                for (i, dev) in connected.iter().enumerate() {
                    sec = sec.child(self.render_device_row("conn", i, dev, cx));
                }
                scroll = scroll.child(sec);
            }

            if !paired.is_empty() {
                let mut sec = div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(section_header("PAIRED", None));
                for (i, dev) in paired.iter().enumerate() {
                    sec = sec.child(self.render_device_row("paired", i, dev, cx));
                }
                scroll = scroll.child(sec);
            }

            let toggle_chip = div()
                .id("bt-toggle-unnamed")
                .px(px(6.0))
                .py(px(2.0))
                .border_1()
                .border_color(if self.show_unnamed {
                    theme::border_active()
                } else {
                    theme::border()
                })
                .bg(if self.show_unnamed {
                    theme::surface_active()
                } else {
                    theme::surface_elevated()
                })
                .text_color(if self.show_unnamed {
                    theme::accent()
                } else {
                    theme::fg_muted()
                })
                .text_size(theme::text_px(9.0))
                .font_weight(FontWeight::BOLD)
                .cursor_pointer()
                .on_click(cx.listener(|this, _evt, _window, cx| {
                    this.show_unnamed = !this.show_unnamed;
                    cx.notify();
                }))
                .child(if self.show_unnamed {
                    "Show unnamed: ON"
                } else {
                    "Show unnamed: OFF"
                })
                .into_any_element();

            let mut avail_sec = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(section_header("AVAILABLE", Some(toggle_chip)));
            if available.is_empty() {
                avail_sec = avail_sec.child(empty_state(
                    "No nearby devices",
                    "Press Scan or Ctrl+R to discover Bluetooth devices.",
                ));
            } else {
                for (i, dev) in available.iter().enumerate() {
                    avail_sec = avail_sec.child(self.render_device_row("avail", i, dev, cx));
                }
            }
            scroll = scroll.child(avail_sec);
            root = root.child(scroll);
        } else {
            root = root.child(empty_state(
                "Bluetooth is turned off",
                "Enable the adapter toggle above to connect devices.",
            ));
        }

        if let Some(req) = self.pairing_request.clone() {
            root = root.child(self.render_pairing_modal(&req, cx));
        } else if let Some(target) = self.confirm_remove.clone() {
            root = root.child(confirm_danger_modal(
                "bt-confirm-rm-scrim",
                "bt-confirm-rm-close",
                "bt-confirm-rm-cancel",
                "bt-confirm-rm-accept",
                "REMOVE DEVICE",
                format!(
                    "Remove \"{}\"? You will need to pair it again to reconnect.",
                    target.name
                ),
                "Remove",
                cx.listener(|this, _evt, _window, cx| {
                    this.confirm_remove = None;
                    cx.notify();
                }),
                cx.listener(move |this, _evt, _window, cx| {
                    this.confirm_remove = None;
                    if let Err(err) = this.backend.bt_remove(target.address.clone()) {
                        cx.emit(ErrorToastEvent(err.to_string()));
                    }
                    cx.notify();
                }),
            ));
        } else if let Some(addr) = self.audio_profile_device_address.as_deref()
            && let Some(dev) = self
                .snapshot
                .devices
                .iter()
                .find(|d| d.address == addr && d.connected && d.audio.is_some())
                .cloned()
        {
            root = root.child(self.render_audio_profile_modal(&dev, cx));
        }

        root
    }
}
