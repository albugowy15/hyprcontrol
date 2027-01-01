//! Reusable stateless GPUI UI components matching the finalized Figma tokens.

use std::process::{Command, Stdio};
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled,
    Window, div, px,
};

use crate::models::WifiSecurityKind;
use crate::ui::assets::{ICON_CLOSE, ICON_LOCK, ICON_MORE_HORIZONTAL, icon_svg};
use crate::ui::theme;

/// Event emitted by tab views when an operation fails locally and should be shown as a toast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorToastEvent(pub String);

/// Visual variant for [`action_button`] and [`split_button`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ButtonVariant {
    /// High-contrast accent fill (`#36C692` with `#101010` text).
    Primary,
    /// Elevated neutral button (`#1E1E1E` with `#282828` border).
    Secondary,
    /// High-contrast destructive button (`#3A1622` with `#F38BA8` border and `#FF9DB8` text).
    Danger,
    /// Subtle transparent button with muted label.
    Ghost,
}

/// Horizontal sizing mode for [`action_button`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ButtonWidth {
    /// Fit text content plus horizontal padding.
    Auto,
    /// Expand equally inside a flex row (used in modal footers).
    Fill,
    /// Fixed pixel width to prevent layout shifts when button labels change.
    Fixed(u16),
}

/// Color tone for [`badge`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    /// Accent green tint.
    Accent,
    /// Neutral elevated muted badge.
    Muted,
    /// Amber warning tint.
    Warning,
    /// High-contrast danger tint.
    Danger,
}

/// Binary state for [`toggle_switch`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ToggleState {
    /// Radio or feature enabled.
    On,
    /// Radio or feature disabled.
    Off,
}

/// Value font size for [`stat_card`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum StatValueSize {
    /// Standard `15px Bold` value readout.
    Regular,
    /// Compact `12px Bold` readout for longer strings like `52.3 / 63.0 Wh`.
    Compact,
}

/// Interactive `34×18px` `0px`-radius toggle switch.
pub fn toggle_switch(
    id: impl Into<ElementId>,
    state: ToggleState,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let is_on = state == ToggleState::On;
    let (track_bg, track_border, thumb_color) = if is_on {
        (theme::accent(), theme::border_active(), theme::bg())
    } else {
        (
            theme::surface_elevated(),
            theme::border(),
            theme::fg_muted(),
        )
    };

    let mut el = div()
        .id(id)
        .w(px(34.0))
        .h(px(18.0))
        .p(px(3.0))
        .flex()
        .items_center()
        .border_1()
        .border_color(track_border)
        .bg(track_bg)
        .rounded_none()
        .flex_shrink_0();

    el = if is_on {
        el.justify_end()
    } else {
        el.justify_start()
    };

    if disabled {
        el = el.opacity(0.45);
    } else {
        el = el.cursor_pointer().on_click(on_click);
    }

    el.child(div().size(px(10.0)).bg(thumb_color).rounded_none())
}

/// Renders a crisp `0px`-radius action button.
pub fn action_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    width: ButtonWidth,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (bg, border_color, text_color, weight) = match variant {
        ButtonVariant::Primary => (
            theme::accent(),
            theme::border_active(),
            theme::accent_text(),
            FontWeight::BOLD,
        ),
        ButtonVariant::Secondary => (
            theme::surface_elevated(),
            theme::border(),
            theme::fg(),
            FontWeight::MEDIUM,
        ),
        ButtonVariant::Danger => (
            theme::danger_bg(),
            theme::border_danger(),
            theme::danger(),
            FontWeight::BOLD,
        ),
        ButtonVariant::Ghost => (
            gpui::transparent_black(),
            theme::border(),
            theme::fg_muted(),
            FontWeight::MEDIUM,
        ),
    };

    let mut el = div()
        .id(id)
        .px(px(10.0))
        .py(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(border_color)
        .bg(bg)
        .text_color(text_color)
        .text_size(theme::text_px(10.0))
        .font_weight(weight)
        .rounded_none()
        .flex_shrink_0()
        .whitespace_nowrap();

    match width {
        ButtonWidth::Auto => {}
        ButtonWidth::Fill => el = el.flex_1(),
        ButtonWidth::Fixed(w) => el = el.w(px(f32::from(w))),
    }

    if disabled {
        el = el.opacity(0.45);
    } else {
        el = el.cursor_pointer().on_click(on_click);
    }

    el.child(label.into())
}

/// Renders a unified `[ Connect | ••• ]` split button sharing one outer `1px` border.
pub fn split_button(
    action_id: impl Into<ElementId>,
    menu_id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    disabled: bool,
    on_action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_menu_toggle: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (outer_bg, outer_border, text_color, divider_color, weight) = match variant {
        ButtonVariant::Primary => (
            theme::accent(),
            theme::border_active(),
            theme::accent_text(),
            theme::primary_divider(),
            FontWeight::BOLD,
        ),
        ButtonVariant::Danger => (
            theme::danger_bg(),
            theme::border_danger(),
            theme::danger(),
            theme::border_danger(),
            FontWeight::BOLD,
        ),
        ButtonVariant::Secondary | ButtonVariant::Ghost => (
            theme::surface_elevated(),
            theme::border(),
            theme::fg(),
            theme::border(),
            FontWeight::MEDIUM,
        ),
    };

    let mut action_seg = div()
        .id(action_id)
        .px(px(10.0))
        .py(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .text_color(text_color)
        .text_size(theme::text_px(10.0))
        .font_weight(weight)
        .whitespace_nowrap();

    let mut more_seg = div()
        .id(menu_id)
        .w(px(26.0))
        .h_full()
        .py(px(5.0))
        .flex()
        .items_center()
        .justify_center();

    if disabled {
        action_seg = action_seg.opacity(0.5);
    } else {
        action_seg = action_seg.cursor_pointer().on_click(on_action);
        more_seg = more_seg
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, on_menu_toggle);
    }

    div()
        .flex()
        .flex_row()
        .items_stretch()
        .border_1()
        .border_color(outer_border)
        .bg(outer_bg)
        .rounded_none()
        .flex_shrink_0()
        .child(action_seg.child(label.into()))
        .child(div().w(px(1.0)).bg(divider_color).flex_shrink_0())
        .child(more_seg.child(icon_svg(ICON_MORE_HORIZONTAL, 12.0, text_color)))
}

/// Renders an uppercase `9px Bold` status badge with crisp `1px` border.
#[must_use]
pub fn badge(label: impl Into<SharedString>, tone: BadgeTone) -> AnyElement {
    let (bg, border_color, text_color) = match tone {
        BadgeTone::Accent => (
            theme::surface_active(),
            theme::border_active(),
            theme::accent(),
        ),
        BadgeTone::Muted => (
            theme::surface_elevated(),
            theme::border(),
            theme::fg_muted(),
        ),
        BadgeTone::Warning => (
            theme::warning_bg(),
            theme::border_warning(),
            theme::warning(),
        ),
        BadgeTone::Danger => (theme::danger_bg(), theme::border_danger(), theme::danger()),
    };

    div()
        .px(px(6.0))
        .py(px(2.0))
        .border_1()
        .border_color(border_color)
        .bg(bg)
        .text_color(text_color)
        .text_size(theme::text_px(9.0))
        .font_weight(FontWeight::BOLD)
        .rounded_none()
        .flex_shrink_0()
        .whitespace_nowrap()
        .child(label.into())
        .into_any_element()
}

/// Renders the unified two-variant Wi-Fi `SecurityBadge` (`Open` muted vs `Protected` amber + lock).
#[must_use]
pub fn security_badge(kind: WifiSecurityKind) -> AnyElement {
    if !kind.is_protected() {
        return badge(kind.badge_label(), BadgeTone::Muted);
    }

    div()
        .px(px(6.0))
        .py(px(2.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .border_1()
        .border_color(theme::border_warning())
        .bg(theme::warning_bg())
        .text_color(theme::warning())
        .text_size(theme::text_px(9.0))
        .font_weight(FontWeight::BOLD)
        .rounded_none()
        .flex_shrink_0()
        .whitespace_nowrap()
        .child(icon_svg(ICON_LOCK, 10.0, theme::warning()))
        .child(kind.badge_label())
        .into_any_element()
}

/// Renders a Battery & Power telemetry card (`HEALTH`, `CAPACITY`, `CYCLES`, `CHARGE LIMIT`).
#[must_use]
pub fn stat_card(
    label: &'static str,
    value: impl Into<SharedString>,
    value_size: StatValueSize,
) -> AnyElement {
    let val_px = match value_size {
        StatValueSize::Regular => 15.0,
        StatValueSize::Compact => 12.0,
    };

    div()
        .flex_1()
        .min_w_0()
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border())
        .px(px(12.0))
        .py(px(10.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .rounded_none()
        .child(
            div()
                .text_size(theme::text_px(9.0))
                .font_weight(FontWeight::BOLD)
                .text_color(theme::fg_muted())
                .whitespace_nowrap()
                .child(label),
        )
        .child(
            div()
                .text_size(theme::text_px(val_px))
                .font_weight(FontWeight::BOLD)
                .text_color(theme::fg())
                .whitespace_nowrap()
                .child(value.into()),
        )
        .into_any_element()
}

/// Renders a compact section header with optional right-side accessory element.
#[must_use]
pub fn section_header(label: impl Into<SharedString>, right: Option<AnyElement>) -> AnyElement {
    let mut row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(theme::text_px(9.0))
                .font_weight(FontWeight::BOLD)
                .text_color(theme::fg_muted())
                .whitespace_nowrap()
                .child(label.into()),
        );
    if let Some(el) = right {
        row = row.child(el);
    }
    row.into_any_element()
}

/// Renders a floating high-contrast error toast with a dismiss button.
pub fn error_toast(
    id: impl Into<ElementId>,
    close_id: impl Into<ElementId>,
    message: impl Into<SharedString>,
    on_dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .occlude()
        .relative()
        .min_w(px(260.0))
        .max_w(px(360.0))
        .pl(px(12.0))
        .pr(px(10.0))
        .py(px(9.0))
        .bg(theme::danger_bg())
        .border_1()
        .border_color(theme::border_danger())
        .shadow_md()
        .rounded_none()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(2.0))
                .bg(theme::border_danger()),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(theme::text_px(9.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::border_danger())
                        .child("ERROR"),
                )
                .child(
                    div()
                        .id(close_id)
                        .cursor_pointer()
                        .p(px(2.0))
                        .on_click(on_dismiss)
                        .child(icon_svg(ICON_CLOSE, 11.0, theme::danger())),
                ),
        )
        .child(
            div()
                .text_size(theme::text_px(10.0))
                .text_color(theme::danger())
                .child(message.into()),
        )
        .into_any_element()
}

/// Renders a muted centered empty state box.
#[must_use]
pub fn empty_state(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
) -> AnyElement {
    div()
        .w_full()
        .py(px(28.0))
        .px(px(16.0))
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border())
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .rounded_none()
        .child(
            div()
                .text_size(theme::text_px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(theme::fg())
                .child(title.into()),
        )
        .child(
            div()
                .text_size(theme::text_px(10.0))
                .text_color(theme::fg_muted())
                .child(subtitle.into()),
        )
        .into_any_element()
}

/// Renders a centered modal over a darkened translucent backdrop scrim.
pub fn modal_scrim(id: impl Into<ElementId>, content: impl IntoElement) -> impl IntoElement {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .bg(theme::scrim())
        .flex()
        .items_center()
        .justify_center()
        .child(content)
}

/// Renders a centered destructive confirmation modal with Cancel and Danger Confirm buttons.
#[expect(
    clippy::too_many_arguments,
    reason = "reusable confirmation dialog accepts explicit element ids, copy, and two handlers"
)]
pub fn confirm_danger_modal(
    scrim_id: impl Into<ElementId>,
    close_id: impl Into<ElementId>,
    cancel_id: impl Into<ElementId>,
    confirm_id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    message: impl Into<SharedString>,
    confirm_label: impl Into<SharedString>,
    on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let cancel_cb = Rc::new(on_cancel);
    let close_cb = Rc::clone(&cancel_cb);

    modal_scrim(
        scrim_id,
        div()
            .w(px(380.0))
            .p(px(18.0))
            .bg(theme::surface())
            .border(px(1.5))
            .border_color(theme::border_danger())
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
                            .min_w_0()
                            .text_size(theme::text_px(11.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::danger())
                            .truncate()
                            .child(title.into()),
                    )
                    .child(
                        div()
                            .id(close_id)
                            .cursor_pointer()
                            .p(px(2.0))
                            .on_click(move |evt, window, cx| close_cb(evt, window, cx))
                            .child(icon_svg(ICON_CLOSE, 13.0, theme::fg_muted())),
                    ),
            )
            .child(
                div()
                    .text_size(theme::text_px(10.0))
                    .text_color(theme::fg_muted())
                    .child(message.into()),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(action_button(
                        cancel_id,
                        "Cancel",
                        ButtonVariant::Secondary,
                        ButtonWidth::Fill,
                        false,
                        move |evt, window, cx| cancel_cb(evt, window, cx),
                    ))
                    .child(action_button(
                        confirm_id,
                        confirm_label,
                        ButtonVariant::Danger,
                        ButtonWidth::Fill,
                        false,
                        on_confirm,
                    )),
            ),
    )
    .into_any_element()
}

/// Spawns `nm-connection-editor` detached with null stdio so it outlives `HyprControl`.
///
/// # Errors
///
/// Returns an `std::io::Error` if `nm-connection-editor` cannot be spawned.
pub fn spawn_nm_connection_editor() -> Result<(), std::io::Error> {
    Command::new("nm-connection-editor")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}
