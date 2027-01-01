//! Audio tab view backed by native `PipeWire` with live peak visualizers.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Anchor, AnyElement, Bounds, Context, EventEmitter, FontWeight, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, anchored, canvas, deferred,
    div, point, px, relative,
};

use crate::backend::traits::BackendClient;
use crate::models::{
    AUDIO_MAX_VOLUME_PERCENT, AudioCardItem, AudioDeviceItem, AudioLevels, AudioMeterKey,
    AudioMeterScope, AudioSnapshot, AudioStreamItem, AudioSubTab, BluetoothAudioProfile,
};
use crate::ui::assets::{ICON_CHEVRON_DOWN, ICON_CLOSE, ICON_VOLUME_HIGH, icon_svg, volume_icon};
use crate::ui::components::{
    BadgeTone, ButtonVariant, ButtonWidth, ErrorToastEvent, action_button, badge, empty_state,
    modal_scrim, section_header,
};
use crate::ui::theme;

/// Minimum interval between backend volume updates while dragging a slider.
const DRAG_SEND_INTERVAL: Duration = Duration::from_millis(30);

/// Identifies which volume slider is being rendered or dragged.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
enum SliderTarget {
    Sink(u32),
    Source(u32),
    PlaybackStream(u32),
    RecordingStream(u32),
}

impl SliderTarget {
    const fn is_input(self) -> bool {
        matches!(self, Self::Source(_) | Self::RecordingStream(_))
    }

    const fn meter_key(self) -> AudioMeterKey {
        match self {
            Self::Sink(id) => AudioMeterKey::Sink(id),
            Self::Source(id) => AudioMeterKey::Source(id),
            Self::PlaybackStream(id) => AudioMeterKey::PlaybackStream(id),
            Self::RecordingStream(id) => AudioMeterKey::RecordingStream(id),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum StreamDropdownKey {
    Playback(u32),
    Recording(u32),
}

struct ActiveSliderDrag {
    target: SliderTarget,
    value_pct: u16,
    last_sent: Instant,
}

/// Interactive GPUI view for native `PipeWire` audio devices, app streams, and visualizers.
pub struct AudioView<B: BackendClient> {
    backend: Arc<B>,
    snapshot: AudioSnapshot,
    levels: AudioLevels,
    sub_tab: AudioSubTab,
    tab_active: bool,
    open_dropdown: Option<StreamDropdownKey>,
    profile_modal_card_id: Option<u32>,
    switching_profile: Option<(u32, u32)>,
    active_drag: Option<ActiveSliderDrag>,
    slider_bounds: Rc<RefCell<HashMap<SliderTarget, Bounds<Pixels>>>>,
}

impl<B: BackendClient> EventEmitter<ErrorToastEvent> for AudioView<B> {}

impl<B: BackendClient> AudioView<B> {
    /// Creates a new [`AudioView`] bound to `backend`.
    #[must_use]
    pub fn new(backend: Arc<B>) -> Self {
        Self {
            backend,
            snapshot: AudioSnapshot::default(),
            levels: AudioLevels::default(),
            sub_tab: AudioSubTab::Playback,
            tab_active: false,
            open_dropdown: None,
            profile_modal_card_id: None,
            switching_profile: None,
            active_drag: None,
            slider_bounds: Rc::new(RefCell::new(HashMap::new())),
        }
    }

    /// Replaces the displayed audio graph snapshot.
    pub fn apply_snapshot(&mut self, snapshot: AudioSnapshot, cx: &mut Context<Self>) {
        self.snapshot = snapshot;
        if let Some(open) = self.open_dropdown {
            let exists = match open {
                StreamDropdownKey::Playback(id) => {
                    self.snapshot.playback_streams.iter().any(|s| s.id == id)
                }
                StreamDropdownKey::Recording(id) => {
                    self.snapshot.recording_streams.iter().any(|s| s.id == id)
                }
            };
            if !exists {
                self.open_dropdown = None;
            }
        }
        if let Some(card_id) = self.profile_modal_card_id
            && !self.snapshot.cards.iter().any(|c| c.id == card_id)
        {
            self.profile_modal_card_id = None;
            self.switching_profile = None;
        }
        if let Some((card_id, profile_index)) = self.switching_profile {
            let done = self
                .snapshot
                .cards
                .iter()
                .find(|c| c.id == card_id)
                .is_none_or(|c| c.active_profile().is_some_and(|p| p.index == profile_index));
            if done {
                self.switching_profile = None;
            }
        }
        cx.notify();
    }

    /// Replaces the live peak meter readings for the currently visible sub-tab.
    pub fn apply_levels(&mut self, levels: AudioLevels, cx: &mut Context<Self>) {
        self.levels = levels;
        if let Some(card_id) = self.profile_modal_card_id
            && !self.snapshot.cards.iter().any(|c| c.id == card_id)
        {
            self.profile_modal_card_id = None;
            self.switching_profile = None;
        }
        if let Some((card_id, profile_index)) = self.switching_profile {
            let done = self
                .snapshot
                .cards
                .iter()
                .find(|c| c.id == card_id)
                .is_none_or(|c| c.active_profile().is_some_and(|p| p.index == profile_index));
            if done {
                self.switching_profile = None;
            }
        }
        cx.notify();
    }

    /// Activates or deactivates scoped peak metering based on top-level tab visibility.
    pub fn set_tab_active(&mut self, active: bool, cx: &mut Context<Self>) {
        self.tab_active = active;
        if !active {
            self.open_dropdown = None;
            self.profile_modal_card_id = None;
            self.switching_profile = None;
            self.active_drag = None;
            self.levels.peaks.clear();
        }
        let scope = if active {
            self.sub_tab.meter_scope()
        } else {
            AudioMeterScope::None
        };
        if let Err(err) = self.backend.audio_set_meter_scope(scope) {
            cx.emit(ErrorToastEvent(err.to_string()));
        }
        if active && let Err(err) = self.backend.audio_refresh() {
            cx.emit(ErrorToastEvent(err.to_string()));
        }
        if let Some(card_id) = self.profile_modal_card_id
            && !self.snapshot.cards.iter().any(|c| c.id == card_id)
        {
            self.profile_modal_card_id = None;
            self.switching_profile = None;
        }
        if let Some((card_id, profile_index)) = self.switching_profile {
            let done = self
                .snapshot
                .cards
                .iter()
                .find(|c| c.id == card_id)
                .is_none_or(|c| c.active_profile().is_some_and(|p| p.index == profile_index));
            if done {
                self.switching_profile = None;
            }
        }
        cx.notify();
    }

    /// Forces an immediate `PipeWire` audio snapshot refresh (bound to `Ctrl+R`).
    pub fn trigger_refresh(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = self.backend.audio_refresh() {
            cx.emit(ErrorToastEvent(err.to_string()));
        }
    }

    /// Returns `true` if a profile modal or stream device selector dropdown is currently open.
    #[must_use]
    pub fn has_open_overlay(&self) -> bool {
        self.profile_modal_card_id.is_some() || self.open_dropdown.is_some()
    }

    /// Dismisses the topmost open modal or stream device selector dropdown.
    pub fn dismiss_overlay(&mut self, cx: &mut Context<Self>) {
        if self.profile_modal_card_id.take().is_some() {
            self.switching_profile = None;
            cx.notify();
        } else if self.open_dropdown.take().is_some() {
            cx.notify();
        }
    }

    fn switch_sub_tab(&mut self, next: AudioSubTab, cx: &mut Context<Self>) {
        if self.sub_tab == next {
            return;
        }
        self.sub_tab = next;
        self.open_dropdown = None;
        self.profile_modal_card_id = None;
        self.switching_profile = None;
        self.active_drag = None;
        self.levels.peaks.clear();
        self.slider_bounds.borrow_mut().clear();
        if self.tab_active
            && let Err(err) = self.backend.audio_set_meter_scope(next.meter_scope())
        {
            cx.emit(ErrorToastEvent(err.to_string()));
        }
        if let Some(card_id) = self.profile_modal_card_id
            && !self.snapshot.cards.iter().any(|c| c.id == card_id)
        {
            self.profile_modal_card_id = None;
            self.switching_profile = None;
        }
        if let Some((card_id, profile_index)) = self.switching_profile {
            let done = self
                .snapshot
                .cards
                .iter()
                .find(|c| c.id == card_id)
                .is_none_or(|c| c.active_profile().is_some_and(|p| p.index == profile_index));
            if done {
                self.switching_profile = None;
            }
        }
        cx.notify();
    }

    fn displayed_volume(&self, target: SliderTarget, snapshot_volume: u16) -> u16 {
        if let Some(drag) = &self.active_drag
            && drag.target == target
        {
            return drag.value_pct;
        }
        snapshot_volume
    }

    fn send_volume(&self, target: SliderTarget, volume_percent: u16, cx: &mut Context<Self>) {
        let clamped = volume_percent.min(AUDIO_MAX_VOLUME_PERCENT);
        let res = match target {
            SliderTarget::Sink(id) => self.backend.audio_set_sink_volume(id, clamped),
            SliderTarget::Source(id) => self.backend.audio_set_source_volume(id, clamped),
            SliderTarget::PlaybackStream(id) => {
                self.backend.audio_set_playback_stream_volume(id, clamped)
            }
            SliderTarget::RecordingStream(id) => {
                self.backend.audio_set_recording_stream_volume(id, clamped)
            }
        };
        if let Err(err) = res {
            cx.emit(ErrorToastEvent(err.to_string()));
        }
    }

    fn send_mute(&self, target: SliderTarget, muted: bool, cx: &mut Context<Self>) {
        let res = match target {
            SliderTarget::Sink(id) => self.backend.audio_set_sink_mute(id, muted),
            SliderTarget::Source(id) => self.backend.audio_set_source_mute(id, muted),
            SliderTarget::PlaybackStream(id) => {
                self.backend.audio_set_playback_stream_mute(id, muted)
            }
            SliderTarget::RecordingStream(id) => {
                self.backend.audio_set_recording_stream_mute(id, muted)
            }
        };
        if let Err(err) = res {
            cx.emit(ErrorToastEvent(err.to_string()));
        }
    }

    fn pct_from_pointer(&self, target: SliderTarget, x: Pixels) -> Option<u16> {
        let bounds = *self.slider_bounds.borrow().get(&target)?;
        let width = f32::from(bounds.size.width);
        if width <= 1.0 {
            return None;
        }
        let rel = ((f32::from(x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped 0.0..=1.0 scaled by 150 always fits cleanly in u16"
        )]
        Some((rel * f32::from(AUDIO_MAX_VOLUME_PERCENT)).round() as u16)
    }

    fn handle_root_mouse_move(
        &mut self,
        evt: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.active_drag.as_ref().map(|d| d.target) else {
            return;
        };
        if !evt.dragging() {
            if let Some(drag) = self.active_drag.take() {
                self.send_volume(drag.target, drag.value_pct, cx);
                cx.notify();
            }
            return;
        }
        let Some(pct) = self.pct_from_pointer(target, evt.position.x) else {
            return;
        };
        let mut should_send = false;
        if let Some(drag) = self.active_drag.as_mut() {
            drag.value_pct = pct;
            if drag.last_sent.elapsed() >= DRAG_SEND_INTERVAL {
                drag.last_sent = Instant::now();
                should_send = true;
            }
        }
        if should_send {
            self.send_volume(target, pct, cx);
        }
        if let Some(card_id) = self.profile_modal_card_id
            && !self.snapshot.cards.iter().any(|c| c.id == card_id)
        {
            self.profile_modal_card_id = None;
            self.switching_profile = None;
        }
        if let Some((card_id, profile_index)) = self.switching_profile {
            let done = self
                .snapshot
                .cards
                .iter()
                .find(|c| c.id == card_id)
                .is_none_or(|c| c.active_profile().is_some_and(|p| p.index == profile_index));
            if done {
                self.switching_profile = None;
            }
        }
        cx.notify();
    }

    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = self.active_drag.take() {
            self.send_volume(drag.target, drag.value_pct, cx);
            cx.notify();
        }
    }

    fn render_header(cx: &mut Context<Self>) -> AnyElement {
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
                    .child(icon_svg(ICON_VOLUME_HIGH, 16.0, theme::accent()))
                    .child(
                        div()
                            .text_size(theme::text_px(14.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::fg())
                            .child("Audio"),
                    ),
            )
            .child(action_button(
                "audio-refresh-btn",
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

    fn render_sub_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut bar = div()
            .w_full()
            .flex()
            .flex_row()
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface());

        for (idx, tab) in AudioSubTab::ALL.into_iter().enumerate() {
            let is_active = self.sub_tab == tab;
            let count = match tab {
                AudioSubTab::Playback => self.snapshot.playback_streams.len(),
                AudioSubTab::Recording => self.snapshot.recording_streams.len(),
                AudioSubTab::Output => self.snapshot.output_devices.len(),
                AudioSubTab::Input => self.snapshot.input_devices.len(),
                AudioSubTab::Profiles => self.snapshot.cards.len(),
            };
            let label = if count > 0 {
                format!("{} ({count})", tab.label())
            } else {
                tab.label().to_owned()
            };

            let mut btn = div()
                .id(("audio-sub-tab", idx))
                .relative()
                .flex_1()
                .min_h(px(30.0))
                .py(px(5.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(if is_active {
                    theme::surface_active()
                } else {
                    theme::surface()
                })
                .text_size(theme::text_px(10.0))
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
                    this.switch_sub_tab(tab, cx);
                }))
                .child(label);

            if idx > 0 {
                btn = btn.border_l_1().border_color(theme::border());
            }
            if is_active {
                btn = btn.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(2.0))
                        .bg(theme::accent()),
                );
            }
            bar = bar.child(btn);
        }

        bar.into_any_element()
    }

    fn peak_color(level: f32, dimmed: bool) -> Hsla {
        if dimmed {
            theme::fg_muted()
        } else if level > 0.92 {
            theme::danger()
        } else if level > 0.75 {
            theme::warning()
        } else {
            theme::accent()
        }
    }

    #[expect(
        clippy::too_many_lines,
        clippy::too_many_arguments,
        reason = "slider control keeps mute button, interactive 0-150% track with 100% tick, readout, and peak meter cohesive"
    )]
    fn render_volume_and_meter(
        &self,
        id_prefix: &'static str,
        index: usize,
        target: SliderTarget,
        snapshot_volume: u16,
        muted: bool,
        dim_meter: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let vol = self.displayed_volume(target, snapshot_volume);
        let max_f = f32::from(AUDIO_MAX_VOLUME_PERCENT);
        let norm_ratio = (f32::from(vol.min(100)) / max_f).clamp(0.0, 1.0);
        let boost_ratio = if vol > 100 {
            (f32::from(vol.min(AUDIO_MAX_VOLUME_PERCENT) - 100) / max_f).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let thumb_ratio = (f32::from(vol.min(AUDIO_MAX_VOLUME_PERCENT)) / max_f).clamp(0.0, 1.0);
        let ref_100_ratio = 100.0 / max_f;

        let peak_raw = self
            .levels
            .peaks
            .get(&target.meter_key())
            .copied()
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let peak_color = Self::peak_color(peak_raw, muted || dim_meter);

        let icon = volume_icon(vol, muted, target.is_input());
        let mute_btn = div()
            .id(SharedString::from(format!("{id_prefix}-mute-{index}")))
            .size(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .border_1()
            .border_color(if muted {
                theme::border_danger()
            } else {
                theme::border()
            })
            .bg(if muted {
                theme::danger_bg()
            } else {
                theme::surface_elevated()
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _evt, _window, cx| {
                this.send_mute(target, !muted, cx);
            }))
            .child(icon_svg(
                icon,
                13.0,
                if muted { theme::danger() } else { theme::fg() },
            ));

        let bounds_map = Rc::clone(&self.slider_bounds);
        let bounds_capture = canvas(
            move |bounds, _window, _cx| {
                bounds_map.borrow_mut().insert(target, bounds);
            },
            |_bounds, (), _window, _cx| {},
        )
        .absolute()
        .inset_0();

        let mut track_inner = div()
            .relative()
            .w_full()
            .h(px(6.0))
            .bg(theme::bg())
            .border_1()
            .border_color(theme::border())
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(relative(norm_ratio))
                    .bg(if muted {
                        theme::fg_muted()
                    } else {
                        theme::accent()
                    }),
            );

        if boost_ratio > 0.0 {
            track_inner = track_inner.child(
                div()
                    .absolute()
                    .left(relative(ref_100_ratio))
                    .top_0()
                    .bottom_0()
                    .w(relative(boost_ratio))
                    .bg(if muted {
                        theme::fg_muted()
                    } else {
                        theme::warning()
                    }),
            );
        }

        // 100% reference tick at 66.67%.
        track_inner = track_inner.child(
            div()
                .absolute()
                .left(relative(ref_100_ratio))
                .top(px(-2.0))
                .bottom(px(-2.0))
                .w(px(1.0))
                .bg(theme::fg_muted()),
        );

        let slider = div()
            .id(SharedString::from(format!("{id_prefix}-slider-{index}")))
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(16.0))
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, evt: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    let pct = this
                        .pct_from_pointer(target, evt.position.x)
                        .unwrap_or(snapshot_volume);
                    this.active_drag = Some(ActiveSliderDrag {
                        target,
                        value_pct: pct,
                        last_sent: Instant::now(),
                    });
                    this.send_volume(target, pct, cx);
                    cx.notify();
                }),
            )
            .child(track_inner)
            .child(
                div()
                    .absolute()
                    .left(relative(thumb_ratio))
                    .top(px(2.0))
                    .w(px(4.0))
                    .h(px(12.0))
                    .ml(px(-2.0))
                    .bg(if muted {
                        theme::fg_muted()
                    } else if vol > 100 {
                        theme::warning()
                    } else {
                        theme::fg()
                    }),
            )
            .child(bounds_capture);

        let pct_color = if muted {
            theme::fg_muted()
        } else if vol > 100 {
            theme::warning()
        } else {
            theme::fg()
        };

        let meter = div()
            .w_full()
            .h(px(4.0))
            .bg(theme::bg())
            .border_1()
            .border_color(theme::border())
            .child(div().h_full().w(relative(peak_raw)).bg(peak_color));

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .child(mute_btn)
                    .child(slider)
                    .child(
                        div()
                            .w(px(38.0))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .text_size(theme::text_px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(pct_color)
                            .child(format!("{vol}%")),
                    ),
            )
            .child(meter)
            .into_any_element()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "stream card integrates app header, anchored device selector dropdown, slider, and peak visualizer"
    )]
    fn render_stream_card(
        &self,
        index: usize,
        stream: &AudioStreamItem,
        is_recording: bool,
        devices: &[AudioDeviceItem],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dropdown_key = if is_recording {
            StreamDropdownKey::Recording(stream.id)
        } else {
            StreamDropdownKey::Playback(stream.id)
        };
        let is_open = self.open_dropdown == Some(dropdown_key);
        let prefix = if is_recording {
            "audio-rec"
        } else {
            "audio-play"
        };

        let current_device_label = stream
            .device_id
            .and_then(|id| devices.iter().find(|d| d.id == id))
            .map_or_else(
                || {
                    if is_recording {
                        "Default Input".to_owned()
                    } else {
                        "Default Output".to_owned()
                    }
                },
                |d| d.description.clone(),
            );

        let mut selector_wrap = div().relative().flex_shrink_0().child(
            div()
                .id(SharedString::from(format!("{prefix}-dev-btn-{index}")))
                .max_w(px(210.0))
                .px(px(8.0))
                .py(px(4.0))
                .bg(theme::surface_elevated())
                .border_1()
                .border_color(if is_open {
                    theme::border_active()
                } else {
                    theme::border()
                })
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _evt, _window, cx| {
                        cx.stop_propagation();
                        if this.open_dropdown == Some(dropdown_key) {
                            this.open_dropdown = None;
                        } else {
                            this.open_dropdown = Some(dropdown_key);
                        }
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(theme::text_px(9.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::fg())
                        .truncate()
                        .child(current_device_label),
                )
                .child(icon_svg(ICON_CHEVRON_DOWN, 11.0, theme::fg_muted())),
        );

        if is_open {
            let stream_id = stream.id;
            let mut menu = div()
                .id(SharedString::from(format!("{prefix}-dev-menu-{index}")))
                .occlude()
                .w(px(260.0))
                .max_h(px(200.0))
                .overflow_y_scroll()
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .shadow_md()
                .flex()
                .flex_col()
                .on_mouse_down_out(cx.listener(|this, _evt, _window, cx| {
                    this.open_dropdown = None;
                    cx.stop_propagation();
                    cx.notify();
                }));

            for (dev_idx, dev) in devices.iter().enumerate() {
                let selected = stream.device_id == Some(dev.id);
                let target_serial = dev.serial;
                let mut item = div()
                    .id(SharedString::from(format!(
                        "{prefix}-dev-opt-{index}-{dev_idx}"
                    )))
                    .w_full()
                    .px(px(10.0))
                    .py(px(7.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .bg(if selected {
                        theme::surface_active()
                    } else {
                        theme::surface()
                    })
                    .on_click(cx.listener(move |this, _evt, _window, cx| {
                        this.open_dropdown = None;
                        let res = if is_recording {
                            this.backend
                                .audio_move_recording_stream(stream_id, target_serial)
                        } else {
                            this.backend
                                .audio_move_playback_stream(stream_id, target_serial)
                        };
                        if let Err(err) = res {
                            cx.emit(ErrorToastEvent(err.to_string()));
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(px(7.0))
                            .flex_shrink_0()
                            .border_1()
                            .border_color(if selected {
                                theme::border_active()
                            } else {
                                theme::border()
                            })
                            .bg(if selected {
                                theme::accent()
                            } else {
                                theme::bg()
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(theme::text_px(10.0))
                            .font_weight(if selected {
                                FontWeight::BOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(theme::fg())
                            .truncate()
                            .child(dev.description.clone()),
                    );
                if dev_idx > 0 {
                    item = item.border_t_1().border_color(theme::border());
                }
                menu = menu.child(item);
            }

            selector_wrap = selector_wrap.child(
                div().absolute().right_0().bottom_0().size_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .offset(point(px(0.0), px(4.0)))
                            .snap_to_window_with_margin(px(8.0))
                            .child(menu),
                    )
                    .with_priority(2),
                ),
            );
        }

        let mut title_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(theme::text_px(11.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::fg())
                            .truncate()
                            .child(stream.app_name.clone()),
                    )
                    .child(if stream.paused {
                        badge("PAUSED", BadgeTone::Muted)
                    } else {
                        div().into_any_element()
                    }),
            );

        if let Some(media) = &stream.media_name
            && !media.eq_ignore_ascii_case(&stream.app_name)
        {
            title_col = title_col.child(
                div()
                    .min_w_0()
                    .text_size(theme::text_px(9.0))
                    .text_color(theme::fg_muted())
                    .truncate()
                    .child(media.clone()),
            );
        }

        let target = if is_recording {
            SliderTarget::RecordingStream(stream.id)
        } else {
            SliderTarget::PlaybackStream(stream.id)
        };

        div()
            .w_full()
            .p(px(12.0))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(title_col)
                    .child(selector_wrap),
            )
            .child(self.render_volume_and_meter(
                prefix,
                index,
                target,
                stream.volume_percent,
                stream.muted,
                stream.paused,
                cx,
            ))
            .into_any_element()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "device card keeps active radio, ACTIVE badge / Set Active button, route subtitle, slider, and peak meter cohesive"
    )]
    fn render_device_card(
        &self,
        index: usize,
        dev: &AudioDeviceItem,
        is_input: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefix = if is_input { "audio-in" } else { "audio-out" };
        let (card_bg, card_border) = if dev.is_default {
            (theme::surface_active(), theme::border_active())
        } else {
            (theme::surface(), theme::border())
        };

        let dev_name = dev.name.clone();
        let action_el = if dev.is_default {
            badge("ACTIVE", BadgeTone::Accent)
        } else {
            action_button(
                SharedString::from(format!("{prefix}-set-active-{index}")),
                "Set Active",
                ButtonVariant::Secondary,
                ButtonWidth::Auto,
                false,
                cx.listener(move |this, _evt, _window, cx| {
                    let res = if is_input {
                        this.backend.audio_set_default_source(dev_name.clone())
                    } else {
                        this.backend.audio_set_default_sink(dev_name.clone())
                    };
                    if let Err(err) = res {
                        cx.emit(ErrorToastEvent(err.to_string()));
                    }
                }),
            )
            .into_any_element()
        };

        let radio = div()
            .size(px(8.0))
            .flex_shrink_0()
            .border_1()
            .border_color(if dev.is_default {
                theme::border_active()
            } else {
                theme::border()
            })
            .bg(if dev.is_default {
                theme::accent()
            } else {
                theme::bg()
            });

        let mut left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(radio)
                    .child(
                        div()
                            .min_w_0()
                            .text_size(theme::text_px(11.0))
                            .font_weight(if dev.is_default {
                                FontWeight::BOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(theme::fg())
                            .truncate()
                            .child(dev.description.clone()),
                    ),
            );

        if let Some(route) = &dev.active_route {
            left = left.child(
                div()
                    .pl(px(16.0))
                    .min_w_0()
                    .text_size(theme::text_px(9.0))
                    .text_color(theme::fg_muted())
                    .truncate()
                    .child(route.clone()),
            );
        }

        let target = if is_input {
            SliderTarget::Source(dev.id)
        } else {
            SliderTarget::Sink(dev.id)
        };

        let mut actions = div().flex().flex_row().items_center().gap(px(6.0));
        if let Some(card_id) = dev.card_id
            && self
                .snapshot
                .cards
                .iter()
                .any(|c| c.id == card_id && !c.profiles.is_empty())
        {
            actions = actions.child(action_button(
                SharedString::from(format!("{prefix}-profile-{index}")),
                "Profile",
                ButtonVariant::Secondary,
                ButtonWidth::Auto,
                false,
                cx.listener(move |this, _evt, _window, cx| {
                    this.profile_modal_card_id = Some(card_id);
                    cx.notify();
                }),
            ));
        }
        actions = actions.child(action_el);

        div()
            .w_full()
            .p(px(12.0))
            .bg(card_bg)
            .border_1()
            .border_color(card_border)
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(left)
                    .child(actions),
            )
            .child(self.render_volume_and_meter(
                prefix,
                index,
                target,
                dev.volume_percent,
                dev.muted,
                false,
                cx,
            ))
            .into_any_element()
    }

    fn render_card_row(index: usize, card: &AudioCardItem, cx: &mut Context<Self>) -> AnyElement {
        let active_profile = card.active_profile();
        let is_off = active_profile
            .is_some_and(|p| p.index == 0 || p.description.eq_ignore_ascii_case("off"));
        let subtitle = active_profile
            .map_or_else(|| "No active profile".to_owned(), |p| p.description.clone());
        let card_id = card.id;

        let mut title_row = div()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .min_w_0()
                    .text_size(theme::text_px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::fg())
                    .truncate()
                    .child(card.description.clone()),
            );

        if is_off {
            title_row = title_row.child(badge("OFF", BadgeTone::Muted));
        }

        div()
            .w_full()
            .p(px(12.0))
            .bg(theme::surface())
            .border_1()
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
                    .flex_col()
                    .gap(px(3.0))
                    .child(title_row)
                    .child(
                        div()
                            .min_w_0()
                            .text_size(theme::text_px(9.0))
                            .text_color(theme::fg_muted())
                            .truncate()
                            .child(subtitle),
                    ),
            )
            .child(action_button(
                SharedString::from(format!("audio-card-profile-{index}")),
                "Change Profile",
                ButtonVariant::Secondary,
                ButtonWidth::Auto,
                false,
                cx.listener(move |this, _evt, _window, cx| {
                    this.profile_modal_card_id = Some(card_id);
                    cx.notify();
                }),
            ))
            .into_any_element()
    }

    fn render_profile_row(
        index: usize,
        card_id: u32,
        profile: &BluetoothAudioProfile,
        switching_profile: Option<(u32, u32)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_switching = switching_profile == Some((card_id, profile.index));
        let busy = switching_profile.is_some_and(|(cid, _)| cid == card_id);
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
            .id(("audio-profile-option", index))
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
            let profile_index = profile.index;
            row = row
                .cursor_pointer()
                .on_click(cx.listener(move |this, _evt, _window, cx| {
                    this.switching_profile = Some((card_id, profile_index));
                    if let Err(err) = this.backend.audio_set_card_profile(card_id, profile_index) {
                        this.switching_profile = None;
                        cx.emit(ErrorToastEvent(err.to_string()));
                    }
                    cx.notify();
                }));
        } else if busy && !is_switching {
            row = row.opacity(0.6);
        }

        row.into_any_element()
    }

    fn render_profile_modal(&self, card: &AudioCardItem, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div()
            .id("audio-profile-list")
            .w_full()
            .max_h(px(280.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(6.0));

        for (idx, profile) in card.profiles.iter().enumerate() {
            list = list.child(Self::render_profile_row(
                idx,
                card.id,
                profile,
                self.switching_profile,
                cx,
            ));
        }

        modal_scrim(
            "audio-profile-scrim",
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
                                .id("audio-profile-close")
                                .cursor_pointer()
                                .p(px(2.0))
                                .on_click(cx.listener(|this, _evt, _window, cx| {
                                    this.profile_modal_card_id = None;
                                    this.switching_profile = None;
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
                        .child(card.description.clone()),
                )
                .child(list),
        )
        .into_any_element()
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.snapshot.available {
            let subtitle = self
                .snapshot
                .error
                .clone()
                .unwrap_or_else(|| "Connecting to PipeWire daemon…".to_owned());
            return empty_state("PipeWire unavailable", subtitle);
        }

        let mut list = div().w_full().flex().flex_col().gap(px(8.0));
        match self.sub_tab {
            AudioSubTab::Playback => {
                list = list.child(section_header("PLAYBACK STREAMS", None));
                if self.snapshot.playback_streams.is_empty() {
                    list = list.child(empty_state(
                        "No active playback",
                        "Applications playing audio will appear here.",
                    ));
                } else {
                    for (idx, stream) in self.snapshot.playback_streams.iter().enumerate() {
                        list = list.child(self.render_stream_card(
                            idx,
                            stream,
                            false,
                            &self.snapshot.output_devices,
                            cx,
                        ));
                    }
                }
            }
            AudioSubTab::Recording => {
                list = list.child(section_header("RECORDING STREAMS", None));
                if self.snapshot.recording_streams.is_empty() {
                    list = list.child(empty_state(
                        "No active recordings",
                        "Applications requesting microphone access will appear here.",
                    ));
                } else {
                    for (idx, stream) in self.snapshot.recording_streams.iter().enumerate() {
                        list = list.child(self.render_stream_card(
                            idx,
                            stream,
                            true,
                            &self.snapshot.input_devices,
                            cx,
                        ));
                    }
                }
            }
            AudioSubTab::Output => {
                list = list.child(section_header("OUTPUT DEVICES", None));
                if self.snapshot.output_devices.is_empty() {
                    list = list.child(empty_state(
                        "No output devices",
                        "Connect speakers, headphones, or an HDMI display.",
                    ));
                } else {
                    for (idx, dev) in self.snapshot.output_devices.iter().enumerate() {
                        list = list.child(self.render_device_card(idx, dev, false, cx));
                    }
                }
            }
            AudioSubTab::Input => {
                list = list.child(section_header("INPUT DEVICES", None));
                if self.snapshot.input_devices.is_empty() {
                    list = list.child(empty_state(
                        "No input devices",
                        "Connect a microphone to adjust input gain and default device.",
                    ));
                } else {
                    for (idx, dev) in self.snapshot.input_devices.iter().enumerate() {
                        list = list.child(self.render_device_card(idx, dev, true, cx));
                    }
                }
            }
            AudioSubTab::Profiles => {
                list = list.child(section_header("AUDIO PROFILES", None));
                if self.snapshot.cards.is_empty() {
                    list = list.child(empty_state(
                        "No configurable audio cards",
                        "Connect an audio interface, HDMI display, or Bluetooth headset.",
                    ));
                } else {
                    for (idx, card) in self.snapshot.cards.iter().enumerate() {
                        list = list.child(Self::render_card_row(idx, card, cx));
                    }
                }
            }
        }

        div()
            .id("audio-scroll-body")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .pr(px(2.0))
            .child(list)
            .into_any_element()
    }
}

impl<B: BackendClient> Render for AudioView<B> {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .id("audio-view-root")
            .relative()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .on_mouse_move(cx.listener(Self::handle_root_mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _evt: &MouseUpEvent, _window, cx| {
                    this.finish_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _evt: &MouseUpEvent, _window, cx| {
                    this.finish_drag(cx);
                }),
            )
            .child(Self::render_header(cx))
            .child(self.render_sub_tabs(cx))
            .child(self.render_body(cx));

        if let Some(card_id) = self.profile_modal_card_id
            && let Some(card) = self.snapshot.cards.iter().find(|c| c.id == card_id)
        {
            root = root.child(self.render_profile_modal(card, cx));
        }

        root
    }
}
