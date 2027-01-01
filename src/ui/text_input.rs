//! Reusable single-line GPUI text input entity with optional masking and paste support.

use gpui::{
    Context, EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::ui::assets::{ICON_EYE, ICON_EYE_OFF, icon_svg};
use crate::ui::theme;

/// Events emitted by [`TextInput`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextInputEvent {
    /// User pressed `Enter`.
    Submit(String),
    /// User pressed `Escape`.
    Cancel,
    /// Input contents changed.
    Changed(String),
}

/// Single-line editable text box with clipboard paste, clear (`Ctrl+U`), and masking.
pub struct TextInput {
    focus_handle: FocusHandle,
    value: String,
    placeholder: String,
    masked: bool,
    reveal: bool,
    digits_only: bool,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    /// Creates a new [`TextInput`] entity state.
    #[must_use]
    pub fn new(
        placeholder: impl Into<String>,
        masked: bool,
        digits_only: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            value: String::new(),
            placeholder: placeholder.into(),
            masked,
            reveal: false,
            digits_only,
        }
    }

    /// Returns the current input value.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Replaces masking and digit-only constraints and clears the current value.
    pub fn reset(
        &mut self,
        placeholder: impl Into<String>,
        masked: bool,
        digits_only: bool,
        cx: &mut Context<Self>,
    ) {
        self.value.clear();
        self.placeholder = placeholder.into();
        self.masked = masked;
        self.reveal = false;
        self.digits_only = digits_only;
        cx.notify();
    }

    /// Clears the current text.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.value.clear();
        cx.notify();
    }

    /// Focuses this input inside `window`.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
    }

    fn append_filtered(&mut self, text: &str) {
        for ch in text.chars() {
            if ch == '\n' || ch == '\r' {
                continue;
            }
            if self.digits_only && !ch.is_ascii_digit() {
                continue;
            }
            self.value.push(ch);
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

        if key == "escape" {
            cx.stop_propagation();
            cx.emit(TextInputEvent::Cancel);
            return;
        }
        if key == "enter" {
            cx.stop_propagation();
            cx.emit(TextInputEvent::Submit(self.value.clone()));
            return;
        }
        if key == "backspace" {
            cx.stop_propagation();
            self.value.pop();
            cx.emit(TextInputEvent::Changed(self.value.clone()));
            cx.notify();
            return;
        }
        if mods.control && key.eq_ignore_ascii_case("u") {
            cx.stop_propagation();
            self.value.clear();
            cx.emit(TextInputEvent::Changed(self.value.clone()));
            cx.notify();
            return;
        }
        if mods.control && key.eq_ignore_ascii_case("v") {
            cx.stop_propagation();
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.append_filtered(&text);
                cx.emit(TextInputEvent::Changed(self.value.clone()));
                cx.notify();
            }
            return;
        }
        if !mods.control && !mods.alt && !mods.platform {
            if let Some(ch) = event.keystroke.key_char.as_deref() {
                cx.stop_propagation();
                self.append_filtered(ch);
                cx.emit(TextInputEvent::Changed(self.value.clone()));
                cx.notify();
            } else if key == "space" && !self.digits_only {
                cx.stop_propagation();
                self.value.push(' ');
                cx.emit(TextInputEvent::Changed(self.value.clone()));
                cx.notify();
            }
        }
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let border_color = if is_focused {
            theme::border_active()
        } else {
            theme::border()
        };

        let is_empty = self.value.is_empty();
        let display_text = if is_empty {
            self.placeholder.clone()
        } else if self.masked && !self.reveal {
            "•".repeat(self.value.chars().count())
        } else {
            self.value.clone()
        };

        let text_color = if is_empty {
            theme::fg_muted()
        } else {
            theme::fg()
        };

        let mut text_row = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_center()
            .text_size(theme::text_px(11.0))
            .text_color(text_color)
            .whitespace_nowrap();

        if is_empty && is_focused {
            text_row = text_row
                .child(
                    div()
                        .w(px(1.5))
                        .h(theme::text_px(13.0))
                        .mr(px(1.0))
                        .bg(theme::accent()),
                )
                .child(display_text);
        } else {
            text_row = text_row.child(display_text);
            if is_focused {
                text_row = text_row.child(
                    div()
                        .w(px(1.5))
                        .h(theme::text_px(13.0))
                        .ml(px(1.0))
                        .bg(theme::accent()),
                );
            }
        }

        let mut container = div()
            .id("text-input")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .w_full()
            .min_h(px(34.0))
            .py(px(6.0))
            .px(px(10.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .bg(theme::bg())
            .border_1()
            .border_color(border_color)
            .rounded_none()
            .cursor_text()
            .on_click(cx.listener(|this, _evt, window, cx| {
                this.focus_handle.focus(window, cx);
            }))
            .child(text_row);

        if self.masked {
            let icon = if self.reveal { ICON_EYE_OFF } else { ICON_EYE };
            container = container.child(
                div()
                    .id("text-input-reveal-toggle")
                    .cursor_pointer()
                    .p(px(2.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _evt, _window, cx| {
                        cx.stop_propagation();
                        this.reveal = !this.reveal;
                        cx.notify();
                    }))
                    .child(icon_svg(icon, 14.0, theme::fg_muted())),
            );
        }

        container
    }
}
