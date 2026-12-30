//! Wi-Fi tab view matching Figma frames `8:119`, `8:441`, and `8:660`.

use std::sync::Arc;

use gpui::{
    Anchor, AnyElement, AppContext, Context, Entity, EventEmitter, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled,
    Subscription, Window, anchored, deferred, div, point, px,
};

use crate::backend::traits::BackendClient;
use crate::models::{
    WifiNetworkItem, WifiSecurityKind, WifiSnapshot, band_detail_label, band_label, signal_level,
};
use crate::ui::assets::{
    ICON_CLOSE, ICON_EDIT, ICON_TRASH, ICON_WIFI_4, icon_svg, wifi_signal_icon,
};
use crate::ui::components::{
    BadgeTone, ButtonVariant, ButtonWidth, ErrorToastEvent, ToggleState, action_button, badge,
    confirm_danger_modal, empty_state, modal_scrim, section_header, security_badge,
    spawn_nm_connection_editor, split_button, toggle_switch,
};
use crate::ui::text_input::{TextInput, TextInputEvent};
use crate::ui::theme;

#[derive(Clone, Debug)]
enum WifiModal {
    Password {
        ssid: String,
        interface: String,
        security: WifiSecurityKind,
        frequency_mhz: Option<u32>,
    },
    Enterprise {
        ssid: String,
        frequency_mhz: Option<u32>,
    },
    ConfirmDisconnect {
        ssid: String,
        interface: String,
    },
    ConfirmForget {
        ssid: String,
    },
}

/// Interactive GPUI view for `NetworkManager` Wi-Fi controls.
pub struct WifiView<B: BackendClient> {
    backend: Arc<B>,
    snapshot: WifiSnapshot,
    open_menu_ssid: Option<String>,
    modal: Option<WifiModal>,
    password_input: Entity<TextInput>,
    _input_sub: Subscription,
}

impl<B: BackendClient> EventEmitter<ErrorToastEvent> for WifiView<B> {}

impl<B: BackendClient> WifiView<B> {
    /// Creates a new [`WifiView`] bound to `backend`.
    #[must_use]
    pub fn new(backend: Arc<B>, cx: &mut Context<Self>) -> Self {
        let password_input =
            cx.new(|cx| TextInput::new("Enter Wi-Fi password", true, false, cx));
        let input_sub = cx.subscribe(&password_input, |this, _input, event, cx| match event {
            TextInputEvent::Submit(password) => {
                this.submit_password(password.clone(), cx);
            }
            TextInputEvent::Cancel => {
                this.modal = None;
                cx.notify();
            }
            TextInputEvent::Changed(_) => {}
        });

        Self {
            backend,
            snapshot: WifiSnapshot::default(),
            open_menu_ssid: None,
            modal: None,
            password_input,
            _input_sub: input_sub,
        }
    }

    /// Replaces the displayed Wi-Fi snapshot.
    pub fn apply_snapshot(&mut self, snapshot: WifiSnapshot, cx: &mut Context<Self>) {
        self.snapshot = snapshot;
        cx.notify();
    }

    /// Returns `true` if a row dropdown or modal dialog is currently open.
    #[must_use]
    pub fn has_open_overlay(&self) -> bool {
        self.modal.is_some() || self.open_menu_ssid.is_some()
    }

    /// Dismisses the topmost open modal or row dropdown menu.
    pub fn dismiss_overlay(&mut self, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            self.modal = None;
            cx.notify();
        } else if self.open_menu_ssid.is_some() {
            self.open_menu_ssid = None;
            cx.notify();
        }
    }

    /// Triggers a Wi-Fi scan (bound to `Ctrl+R`).
    pub fn trigger_refresh(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.radio.enabled
            && let Err(err) = self.backend.scan_wifi()
        {
            cx.emit(ErrorToastEvent(err.to_string()));
        }
    }

    fn open_nm_editor(cx: &mut Context<Self>) {
        if let Err(err) = spawn_nm_connection_editor() {
            cx.emit(ErrorToastEvent(format!(
                "Failed to launch nm-connection-editor: {err}"
            )));
        }
    }

    fn on_connect_clicked(
        &mut self,
        net: &WifiNetworkItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu_ssid = None;

        if net.is_known || net.security == WifiSecurityKind::Open {
            if let Err(err) =
                self.backend
                    .connect_wifi(net.ssid.clone(), net.interface.clone(), None)
            {
                cx.emit(ErrorToastEvent(err.to_string()));
            }
            cx.notify();
            return;
        }

        if net.security == WifiSecurityKind::WpaEap {
            self.modal = Some(WifiModal::Enterprise {
                ssid: net.ssid.clone(),
                frequency_mhz: net.frequency_mhz,
            });
            cx.notify();
            return;
        }

        self.modal = Some(WifiModal::Password {
            ssid: net.ssid.clone(),
            interface: net.interface.clone(),
            security: net.security,
            frequency_mhz: net.frequency_mhz,
        });
        self.password_input.update(cx, |input, cx| {
            input.reset("Enter Wi-Fi password", true, false, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn submit_password(&mut self, password: String, cx: &mut Context<Self>) {
        let Some(WifiModal::Password {
            ssid, interface, ..
        }) = self.modal.take()
        else {
            return;
        };
        if let Err(err) = self
            .backend
            .connect_wifi(ssid, interface, (!password.is_empty()).then_some(password))
        {
            cx.emit(ErrorToastEvent(err.to_string()));
        }
        cx.notify();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.snapshot.radio.enabled;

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
                    .child(icon_svg(ICON_WIFI_4, 16.0, theme::accent()))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::fg())
                            .child("Wi-Fi"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(action_button(
                        "wifi-header-edit",
                        "Edit",
                        ButtonVariant::Secondary,
                        ButtonWidth::Auto,
                        false,
                        cx.listener(|_this, _evt, _window, cx| {
                            Self::open_nm_editor(cx);
                        }),
                    ))
                    .child(toggle_switch(
                        "wifi-power-toggle",
                        if enabled {
                            ToggleState::On
                        } else {
                            ToggleState::Off
                        },
                        !self.snapshot.radio.present,
                        cx.listener(move |this, _evt, _window, cx| {
                            if let Err(err) = this.backend.set_wifi_enabled(!enabled) {
                                cx.emit(ErrorToastEvent(err.to_string()));
                            }
                        }),
                    )),
            )
            .into_any_element()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "active Wi-Fi card keeps CONNECTED badge, details, Disconnect split button, and Edit dropdown cohesive"
    )]
    fn render_active_card(&self, active: &WifiNetworkItem, cx: &mut Context<Self>) -> AnyElement {
        let subtitle = format!(
            "{} · {}",
            band_detail_label(active.frequency_mhz),
            active.security.detail_label()
        );
        let ssid_for_disc = active.ssid.clone();
        let iface_for_disc = active.interface.clone();
        let ssid_for_menu = active.ssid.clone();
        let menu_open = self.open_menu_ssid.as_deref() == Some(active.ssid.as_str());

        let mut trigger_wrap = div().relative().flex_shrink_0().child(split_button(
            "wifi-disconnect",
            "wifi-active-more",
            "Disconnect",
            ButtonVariant::Danger,
            false,
            cx.listener(move |this, _evt, _window, cx| {
                this.open_menu_ssid = None;
                this.modal = Some(WifiModal::ConfirmDisconnect {
                    ssid: ssid_for_disc.clone(),
                    interface: iface_for_disc.clone(),
                });
                cx.notify();
            }),
            cx.listener(move |this, _evt, _window, cx| {
                cx.stop_propagation();
                if this.open_menu_ssid.as_deref() == Some(ssid_for_menu.as_str()) {
                    this.open_menu_ssid = None;
                } else {
                    this.open_menu_ssid = Some(ssid_for_menu.clone());
                }
                cx.notify();
            }),
        ));

        if menu_open {
            trigger_wrap = trigger_wrap.child(
                div()
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size_0()
                    .child(
                        deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .offset(point(px(0.0), px(4.0)))
                                .snap_to_window_with_margin(px(8.0))
                                .child(
                                    div()
                                        .id("wifi-active-dropdown")
                                        .occlude()
                                        .w(px(156.0))
                                        .bg(theme::surface())
                                        .border_1()
                                        .border_color(theme::border())
                                        .shadow_md()
                                        .rounded_none()
                                        .flex()
                                        .flex_col()
                                        .on_mouse_down_out(cx.listener(
                                            |this, _evt, _window, cx| {
                                                this.open_menu_ssid = None;
                                                cx.stop_propagation();
                                                cx.notify();
                                            },
                                        ))
                                        .child(
                                            div()
                                                .id("wifi-active-menu-edit")
                                                .px(px(10.0))
                                                .py(px(7.0))
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(8.0))
                                                .cursor_pointer()
                                                .text_size(px(10.0))
                                                .text_color(theme::fg())
                                                .on_click(cx.listener(
                                                    |this, _evt, _window, cx| {
                                                        this.open_menu_ssid = None;
                                                        Self::open_nm_editor(cx);
                                                    },
                                                ))
                                                .child(icon_svg(ICON_EDIT, 12.0, theme::fg_muted()))
                                                .child("Edit"),
                                        ),
                                ),
                        )
                        .with_priority(1),
                    ),
            );
        }

        div()
            .w_full()
            .px(px(14.0))
            .py(px(12.0))
            .bg(theme::surface_active())
            .border_1()
            .border_color(theme::border_active())
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .rounded_none()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(badge("CONNECTED", BadgeTone::Accent))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::fg())
                                    .truncate()
                                    .child(active.ssid.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(theme::fg_muted())
                            .child(subtitle),
                    ),
            )
            .child(trigger_wrap)
            .into_any_element()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "GPUI network row keeps signal icon, badges, split button, and anchored dropdown cohesive"
    )]
    fn render_network_row(
        &self,
        index: usize,
        net: &WifiNetworkItem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_top = index == 0;
        let is_connecting = self
            .snapshot
            .connecting_ssid
            .as_deref()
            .is_some_and(|s| s == net.ssid);
        let menu_open = self.open_menu_ssid.as_deref() == Some(net.ssid.as_str());
        let band = band_label(net.frequency_mhz);
        let signal_icon = wifi_signal_icon(signal_level(net.strength));
        let signal_color = if is_top {
            theme::accent()
        } else {
            theme::fg()
        };

        let net_for_connect = net.clone();
        let ssid_for_menu = net.ssid.clone();
        let ssid_for_forget = net.ssid.clone();
        let is_known = net.is_known;

        let mut trigger_wrap = div().relative().flex_shrink_0().child(split_button(
            ("wifi-connect", index),
            ("wifi-more", index),
            if is_connecting {
                "Connecting…"
            } else {
                "Connect"
            },
            if is_top {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            },
            is_connecting,
            cx.listener(move |this, _evt, window, cx| {
                this.on_connect_clicked(&net_for_connect, window, cx);
            }),
            cx.listener(move |this, _evt, _window, cx| {
                cx.stop_propagation();
                if this.open_menu_ssid.as_deref() == Some(ssid_for_menu.as_str()) {
                    this.open_menu_ssid = None;
                } else {
                    this.open_menu_ssid = Some(ssid_for_menu.clone());
                }
                cx.notify();
            }),
        ));

        if menu_open {
            // CONTEXT: Floating deferred/anchored overlay matches Figma 06 without shifting rows below.
            trigger_wrap = trigger_wrap.child(
                div()
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size_0()
                    .child(
                        deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .offset(point(px(0.0), px(4.0)))
                                .snap_to_window_with_margin(px(8.0))
                                .child(
                                    div()
                                        .id(("wifi-row-dropdown", index))
                                        .occlude()
                                        .w(px(156.0))
                                        .bg(theme::surface())
                                        .border_1()
                                        .border_color(theme::border())
                                        .shadow_md()
                                        .rounded_none()
                                        .flex()
                                        .flex_col()
                                        .on_mouse_down_out(cx.listener(
                                            |this, _evt, _window, cx| {
                                                this.open_menu_ssid = None;
                                                cx.stop_propagation();
                                                cx.notify();
                                            },
                                        ))
                                        .child(
                                            div()
                                                .id(("wifi-menu-edit", index))
                                                .px(px(10.0))
                                                .py(px(7.0))
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(8.0))
                                                .cursor_pointer()
                                                .text_size(px(10.0))
                                                .text_color(theme::fg())
                                                .on_click(cx.listener(
                                                    |this, _evt, _window, cx| {
                                                        this.open_menu_ssid = None;
                                                        Self::open_nm_editor(cx);
                                                    },
                                                ))
                                                .child(icon_svg(ICON_EDIT, 12.0, theme::fg_muted()))
                                                .child("Edit"),
                                        )
                                        .when(is_known, |menu| {
                                            menu.child(div().w_full().h(px(1.0)).bg(theme::border()))
                                                .child(
                                                    div()
                                                        .id(("wifi-menu-forget", index))
                                                        .px(px(10.0))
                                                        .py(px(7.0))
                                                        .flex()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(8.0))
                                                        .cursor_pointer()
                                                        .text_size(px(10.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(theme::danger())
                                                        .on_click(cx.listener(
                                                            move |this, _evt, _window, cx| {
                                                                this.open_menu_ssid = None;
                                                                this.modal = Some(
                                                                    WifiModal::ConfirmForget {
                                                                        ssid: ssid_for_forget
                                                                            .clone(),
                                                                    },
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(icon_svg(
                                                            ICON_TRASH,
                                                            12.0,
                                                            theme::danger(),
                                                        ))
                                                        .child("Forget"),
                                                )
                                        }),
                                ),
                        )
                        .with_priority(1),
                    ),
            );
        }

        div()
            .w_full()
            .px(px(12.0))
            .py(px(9.0))
            .bg(theme::surface())
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon_svg(signal_icon, 14.0, signal_color))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::fg())
                            .truncate()
                            .child(net.ssid.clone()),
                    )
                    .child(security_badge(net.security))
                    .when(!band.is_empty(), |el| el.child(badge(band, BadgeTone::Muted))),
            )
            .child(trigger_wrap)
            .into_any_element()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "renders both password dialog and enterprise handoff modals in one cohesive match"
    )]
    fn render_modal(&self, modal: &WifiModal, cx: &mut Context<Self>) -> AnyElement {
        match modal {
            WifiModal::Password {
                ssid,
                security,
                frequency_mhz,
                ..
            } => {
                let subtitle = format!(
                    "{} · {}",
                    band_detail_label(*frequency_mhz),
                    security.detail_label()
                );
                let title = format!("CONNECT TO {}", ssid.to_ascii_uppercase());

                modal_scrim(
                    "wifi-password-scrim",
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
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::fg())
                                        .truncate()
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .id("wifi-modal-close")
                                        .cursor_pointer()
                                        .p(px(2.0))
                                        .on_click(cx.listener(|this, _evt, _window, cx| {
                                            this.modal = None;
                                            cx.notify();
                                        }))
                                        .child(icon_svg(ICON_CLOSE, 13.0, theme::fg_muted())),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(theme::fg_muted())
                                .child(subtitle),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::fg_muted())
                                        .child("Password"),
                                )
                                .child(self.password_input.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(8.0))
                                .child(action_button(
                                    "wifi-modal-cancel",
                                    "Cancel",
                                    ButtonVariant::Secondary,
                                    ButtonWidth::Fill,
                                    false,
                                    cx.listener(|this, _evt, _window, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    }),
                                ))
                                .child(action_button(
                                    "wifi-modal-submit",
                                    "Connect",
                                    ButtonVariant::Primary,
                                    ButtonWidth::Fill,
                                    false,
                                    cx.listener(|this, _evt, _window, cx| {
                                        let pw = this.password_input.read(cx).value().to_owned();
                                        this.submit_password(pw, cx);
                                    }),
                                )),
                        ),
                )
                .into_any_element()
            }
            WifiModal::Enterprise {
                ssid,
                frequency_mhz,
            } => {
                let subtitle = format!("{} · WPA-EAP", band_detail_label(*frequency_mhz));
                modal_scrim(
                    "wifi-eap-scrim",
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
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::fg())
                                .child(format!("ENTERPRISE NETWORK: {ssid}")),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(theme::fg_muted())
                                .child(format!(
                                    "{subtitle} — configure 802.1X identity and certificates in nm-connection-editor."
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(8.0))
                                .child(action_button(
                                    "wifi-eap-cancel",
                                    "Cancel",
                                    ButtonVariant::Secondary,
                                    ButtonWidth::Fill,
                                    false,
                                    cx.listener(|this, _evt, _window, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    }),
                                ))
                                .child(action_button(
                                    "wifi-eap-open-editor",
                                    "Open Connection Editor",
                                    ButtonVariant::Primary,
                                    ButtonWidth::Fill,
                                    false,
                                    cx.listener(|this, _evt, _window, cx| {
                                        this.modal = None;
                                        Self::open_nm_editor(cx);
                                    }),
                                )),
                        ),
                )
                .into_any_element()
            }
            WifiModal::ConfirmDisconnect { ssid, interface } => {
                let iface = interface.clone();
                confirm_danger_modal(
                    "wifi-confirm-disc-scrim",
                    "wifi-confirm-disc-close",
                    "wifi-confirm-disc-cancel",
                    "wifi-confirm-disc-accept",
                    "DISCONNECT WI-FI",
                    format!("Disconnect from \"{ssid}\"?"),
                    "Disconnect",
                    cx.listener(|this, _evt, _window, cx| {
                        this.modal = None;
                        cx.notify();
                    }),
                    cx.listener(move |this, _evt, _window, cx| {
                        this.modal = None;
                        if let Err(err) = this
                            .backend
                            .disconnect_wifi((!iface.is_empty()).then(|| iface.clone()))
                        {
                            cx.emit(ErrorToastEvent(err.to_string()));
                        }
                        cx.notify();
                    }),
                )
            }
            WifiModal::ConfirmForget { ssid } => {
                let target = ssid.clone();
                confirm_danger_modal(
                    "wifi-confirm-forget-scrim",
                    "wifi-confirm-forget-close",
                    "wifi-confirm-forget-cancel",
                    "wifi-confirm-forget-accept",
                    "FORGET NETWORK",
                    format!(
                        "Forget \"{ssid}\"? You will need to re-enter the password to reconnect."
                    ),
                    "Forget",
                    cx.listener(|this, _evt, _window, cx| {
                        this.modal = None;
                        cx.notify();
                    }),
                    cx.listener(move |this, _evt, _window, cx| {
                        this.modal = None;
                        if let Err(err) = this.backend.forget_wifi(target.clone()) {
                            cx.emit(ErrorToastEvent(err.to_string()));
                        }
                        cx.notify();
                    }),
                )
            }
        }
    }
}

trait WhenExt: Sized {
    fn when(self, condition: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if condition { f(self) } else { self }
    }
}

impl<T> WhenExt for T {}

impl<B: BackendClient> Render for WifiView<B> {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.snapshot.active_network();
        let available: Vec<WifiNetworkItem> = self
            .snapshot
            .networks
            .iter()
            .filter(|n| !n.is_active)
            .cloned()
            .collect();

        let mut content = div()
            .relative()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.render_header(cx));

        if let Some(active_net) = active {
            content = content.child(self.render_active_card(active_net, cx));
        }

        if self.snapshot.radio.enabled {
            let count_label = if available.len() == 1 {
                "1 network".to_owned()
            } else {
                format!("{} networks", available.len())
            };
            content = content.child(section_header(
                "AVAILABLE NETWORKS",
                Some(
                    div()
                        .text_size(px(9.0))
                        .text_color(theme::fg_muted())
                        .child(count_label)
                        .into_any_element(),
                ),
            ));

            if available.is_empty() {
                content = content.child(empty_state(
                    "No networks found",
                    "Press Ctrl+R to refresh access points.",
                ));
            } else {
                let mut list = div()
                    .id("wifi-network-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .flex()
                    .flex_col();
                for (idx, net) in available.iter().enumerate() {
                    list = list.child(self.render_network_row(idx, net, cx));
                }
                content = content.child(list);
            }
        } else {
            content = content.child(empty_state(
                "Wi-Fi is turned off",
                "Enable the radio toggle above to scan for nearby networks.",
            ));
        }

        if let Some(modal) = self.modal.clone() {
            content = content.child(self.render_modal(&modal, cx));
        }

        content
    }
}
