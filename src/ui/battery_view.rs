//! Battery & Power tab view matching Figma frame `8:355`.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, EventEmitter, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, StatefulInteractiveElement, Styled, Window, div, px, relative,
};

use crate::backend::traits::BackendClient;
use crate::models::{
    BatterySnapshot, BatteryStatus, PowerProfileBackendKind, PowerProfileInfo, format_duration_hm,
};
use crate::ui::assets::{ICON_BATTERY, icon_svg};
use crate::ui::components::{
    BadgeTone, ButtonVariant, ButtonWidth, ErrorToastEvent, StatValueSize, action_button, badge,
    empty_state, section_header, stat_card,
};
use crate::ui::theme;

/// Interactive GPUI view for battery telemetry and system performance profiles.
pub struct BatteryView<B: BackendClient> {
    backend: Arc<B>,
    snapshot: BatterySnapshot,
}

impl<B: BackendClient> EventEmitter<ErrorToastEvent> for BatteryView<B> {}

impl<B: BackendClient> BatteryView<B> {
    /// Creates a new [`BatteryView`] bound to `backend`.
    #[must_use]
    pub fn new(backend: Arc<B>) -> Self {
        Self {
            backend,
            snapshot: BatterySnapshot::default(),
        }
    }

    /// Replaces the displayed Battery & Power snapshot.
    pub fn apply_snapshot(&mut self, snapshot: BatterySnapshot, cx: &mut Context<Self>) {
        self.snapshot = snapshot;
        cx.notify();
    }

    /// Triggers an immediate battery and power profile refresh (bound to `Ctrl+R`).
    pub fn trigger_refresh(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = self.backend.refresh_battery() {
            cx.emit(ErrorToastEvent(err.to_string()));
        }
    }

    fn status_badge_tone(&self) -> BadgeTone {
        let m = &self.snapshot.metrics;
        match m.status {
            BatteryStatus::Charging | BatteryStatus::Full => BadgeTone::Accent,
            BatteryStatus::Limited => BadgeTone::Warning,
            BatteryStatus::Discharging if m.percentage <= 10.0 => BadgeTone::Danger,
            BatteryStatus::Discharging if m.percentage <= 20.0 => BadgeTone::Warning,
            _ => BadgeTone::Muted,
        }
    }

    fn progress_color(&self) -> gpui::Hsla {
        let m = &self.snapshot.metrics;
        if m.status == BatteryStatus::Discharging {
            if m.percentage <= 10.0 {
                return theme::danger();
            }
            if m.percentage <= 20.0 {
                return theme::warning();
            }
        }
        theme::accent()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut title = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(icon_svg(ICON_BATTERY, 16.0, theme::accent()))
            .child(
                div()
                    .text_size(theme::text_px(14.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::fg())
                    .child("Battery & Power"),
            );

        if matches!(
            self.snapshot.metrics.status,
            BatteryStatus::Charging | BatteryStatus::Discharging | BatteryStatus::Full
        ) {
            title = title.child(badge(
                self.snapshot.metrics.status.badge_label(),
                self.status_badge_tone(),
            ));
        }

        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(title)
            .child(action_button(
                "battery-refresh-btn",
                "Refresh",
                ButtonVariant::Secondary,
                ButtonWidth::Auto,
                false,
                cx.listener(|this, _evt, _window, cx| {
                    this.trigger_refresh(cx);
                }),
            ))
            .into_any_element()
    }

    fn render_overview_card(&self) -> AnyElement {
        let m = &self.snapshot.metrics;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "percentage is clamped to 0.0..=100.0 before rounding to integer display"
        )]
        let pct_rounded = m.percentage.round().clamp(0.0, 100.0) as u8;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "normalized 0.0..=1.0 progress ratio maps cleanly to f32 width"
        )]
        let fill_fraction = (m.percentage.clamp(0.0, 100.0) / 100.0) as f32;

        let mut pct_row = div()
            .flex()
            .flex_row()
            .items_baseline()
            .gap(px(10.0))
            .child(
                div()
                    .text_size(theme::text_px(28.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::fg())
                    .child(format!("{pct_rounded}%")),
            );

        if matches!(
            m.status,
            BatteryStatus::Charging | BatteryStatus::Discharging | BatteryStatus::Full
        ) {
            pct_row = pct_row.child(
                div()
                    .text_size(theme::text_px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::fg_muted())
                    .child(m.status.display_label()),
            );
        }

        let mut top_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_end()
            .justify_between()
            .child(pct_row);

        if let Some(secs) = m.time_remaining_secs {
            top_row = top_row.child(
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(theme::text_px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::fg_muted())
                            .child("Remaining Time"),
                    )
                    .child(
                        div()
                            .text_size(theme::text_px(16.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::accent())
                            .child(format_duration_hm(secs)),
                    ),
            );
        }

        div()
            .w_full()
            .p(px(14.0))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .rounded_none()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(top_row)
            .child(
                div()
                    .w_full()
                    .h(px(8.0))
                    .bg(theme::bg())
                    .border_1()
                    .border_color(theme::border())
                    .rounded_none()
                    .child(
                        div()
                            .h_full()
                            .w(relative(fill_fraction))
                            .bg(self.progress_color())
                            .rounded_none(),
                    ),
            )
            .into_any_element()
    }

    fn render_details_grid(&self) -> AnyElement {
        let m = &self.snapshot.metrics;
        let health = m
            .health_percent
            .map_or_else(|| "—".to_owned(), |h| format!("{h:.1}%"));
        let capacity = match (m.energy_full_wh, m.energy_full_design_wh) {
            (Some(full), Some(design)) => format!("{full:.1} / {design:.1} Wh"),
            (Some(full), None) => format!("{full:.1} Wh"),
            _ => "—".to_owned(),
        };
        let cycles = m
            .cycle_count
            .map_or_else(|| "—".to_owned(), |c| c.to_string());
        let charge_limit = m
            .charge_limit_percent
            .map_or_else(|| "—".to_owned(), |l| format!("{l}%"));

        div()
            .w_full()
            .flex()
            .flex_row()
            .gap(px(8.0))
            .child(stat_card("HEALTH", health, StatValueSize::Regular))
            .child(stat_card("CAPACITY", capacity, StatValueSize::Compact))
            .child(stat_card("CYCLES", cycles, StatValueSize::Regular))
            .child(stat_card(
                "CHARGE LIMIT",
                charge_limit,
                StatValueSize::Regular,
            ))
            .into_any_element()
    }

    fn render_profile_card(
        index: usize,
        profile: &PowerProfileInfo,
        is_active: bool,
        is_switching: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id_for_click = profile.id.clone();

        let (bg, border_color, border_w) = if is_active {
            (theme::surface_active(), theme::border_active(), px(1.5))
        } else {
            (theme::surface_elevated(), theme::border(), px(1.0))
        };

        let mut card = div()
            .id(("power-profile-card", index))
            .flex_1()
            .min_w_0()
            .p(px(12.0))
            .bg(bg)
            .border(border_w)
            .border_color(border_color)
            .rounded_none()
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(theme::text_px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::fg())
                            .truncate()
                            .child(profile.label.clone()),
                    )
                    .child(if is_switching {
                        badge("…", BadgeTone::Muted)
                    } else {
                        div().into_any_element()
                    }),
            )
            .child(
                div()
                    .text_size(theme::text_px(9.0))
                    .text_color(theme::fg_muted())
                    .child(profile.description.clone()),
            );

        if !is_active && !is_switching {
            card = card
                .cursor_pointer()
                .on_click(cx.listener(move |this, _evt, _window, cx| {
                    if let Err(err) = this.backend.set_power_profile(id_for_click.clone()) {
                        cx.emit(ErrorToastEvent(err.to_string()));
                    }
                }));
        }

        card.into_any_element()
    }

    fn render_profiles_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let profiles = &self.snapshot.profiles;
        let backend_tone = match profiles.backend {
            PowerProfileBackendKind::Unavailable => BadgeTone::Muted,
            PowerProfileBackendKind::Asusctl | PowerProfileBackendKind::PowerProfilesDaemon => {
                BadgeTone::Accent
            }
        };

        let mut card = div()
            .w_full()
            .p(px(14.0))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .rounded_none()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(section_header(
                "PERFORMANCE PROFILE",
                Some(badge(profiles.backend.badge_label(), backend_tone)),
            ));

        if profiles.available_profiles.is_empty() {
            card = card.child(empty_state(
                "No power profile backend",
                "Install asusctl or power-profiles-daemon to switch profiles.",
            ));
        } else {
            let mut row = div()
                .w_full()
                .flex()
                .flex_row()
                .items_stretch()
                .gap(px(8.0));
            for (idx, profile) in profiles.available_profiles.iter().enumerate() {
                let is_active = profiles
                    .active_profile
                    .as_deref()
                    .is_some_and(|a| a.eq_ignore_ascii_case(&profile.id));
                let is_switching = self
                    .snapshot
                    .switching_profile
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&profile.id));
                row = row.child(Self::render_profile_card(
                    idx,
                    profile,
                    is_active,
                    is_switching,
                    cx,
                ));
            }
            card = card.child(row);
        }

        if let (Some(ac), Some(bat)) = (&profiles.ac_profile, &profiles.battery_profile) {
            card = card.child(
                div()
                    .text_size(theme::text_px(9.0))
                    .text_color(theme::fg_muted())
                    .child(format!("Defaults: AC {ac} · Battery {bat}")),
            );
        }

        card.into_any_element()
    }
}

impl<B: BackendClient> Render for BatteryView<B> {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.render_header(cx))
            .child(self.render_overview_card())
            .child(self.render_details_grid())
            .child(self.render_profiles_section(cx))
    }
}
