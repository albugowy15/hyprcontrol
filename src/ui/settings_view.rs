//! Settings tab view for configuring colorscheme, appearance mode, font family, and font size.

use std::path::PathBuf;

use gpui::{
    Anchor, AnyElement, AppContext, Context, Entity, EventEmitter, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, Window,
    anchored, deferred, div, point, px,
};

use crate::config::{
    AppearanceMode, ColorScheme, Config, DEFAULT_FONT_FAMILY, MAX_FONT_SIZE, MIN_FONT_SIZE,
    ResolvedAppearance, sanitize_font_size, save_config_to,
};
use crate::ui::assets::{ICON_CHEVRON_DOWN, ICON_SETTINGS, icon_svg};
use crate::ui::components::{
    BadgeTone, ButtonVariant, ButtonWidth, ErrorToastEvent, action_button, badge, section_header,
};
use crate::ui::text_input::{TextInput, TextInputEvent};
use crate::ui::theme::{self, ThemePalette};

/// Font size increment applied by the `-` / `+` stepper buttons.
const FONT_SIZE_STEP: f32 = 1.0;

/// Event emitted whenever the user updates a setting inside [`SettingsView`].
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsChangedEvent(pub Config);

/// Filters installed font family names by a case-insensitive substring query.
#[must_use]
pub fn filter_font_names<'a>(fonts: &'a [String], query: &str) -> Vec<&'a str> {
    let needle = query.trim().to_ascii_lowercase();
    fonts
        .iter()
        .map(String::as_str)
        .filter(|name| needle.is_empty() || name.to_ascii_lowercase().contains(&needle))
        .collect()
}

/// Interactive GPUI view for editing and persisting `HyprControl` configuration.
pub struct SettingsView {
    config: Config,
    config_path: PathBuf,
    resolved_appearance: ResolvedAppearance,
    available_fonts: Vec<String>,
    font_dropdown_open: bool,
    font_search: Entity<TextInput>,
    font_query: String,
    _search_sub: Subscription,
}

impl EventEmitter<SettingsChangedEvent> for SettingsView {}
impl EventEmitter<ErrorToastEvent> for SettingsView {}

impl SettingsView {
    /// Creates a new [`SettingsView`] initialized with `config` and the current resolved appearance.
    #[must_use]
    pub fn new(
        config: Config,
        config_path: PathBuf,
        resolved_appearance: ResolvedAppearance,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut available_fonts = cx.text_system().all_font_names();
        for required in [DEFAULT_FONT_FAMILY, config.font_family.as_str()] {
            let trimmed = required.trim();
            if !trimmed.is_empty() && !available_fonts.iter().any(|f| f == trimmed) {
                available_fonts.push(trimmed.to_owned());
            }
        }
        available_fonts.sort_unstable();
        available_fonts.dedup();

        let font_search = cx.new(|cx| TextInput::new("Search fonts…", false, false, cx));
        let search_sub = cx.subscribe(&font_search, |this, _input, event, cx| match event {
            TextInputEvent::Changed(query) => {
                this.font_query.clone_from(query);
                cx.notify();
            }
            TextInputEvent::Submit(query) => {
                let picked = filter_font_names(&this.available_fonts, query)
                    .first()
                    .copied()
                    .map(str::to_owned)
                    .or_else(|| {
                        let trimmed = query.trim();
                        (!trimmed.is_empty()).then(|| trimmed.to_owned())
                    });
                if let Some(font) = picked {
                    this.select_font(font, cx);
                } else {
                    this.dismiss_overlay(cx);
                }
            }
            TextInputEvent::Cancel => {
                this.dismiss_overlay(cx);
            }
        });

        Self {
            config,
            config_path,
            resolved_appearance,
            available_fonts,
            font_dropdown_open: false,
            font_search,
            font_query: String::new(),
            _search_sub: search_sub,
        }
    }

    /// Updates the resolved dark/light appearance reflected in preview swatches and badges.
    pub fn set_resolved_appearance(
        &mut self,
        appearance: ResolvedAppearance,
        cx: &mut Context<Self>,
    ) {
        if self.resolved_appearance != appearance {
            self.resolved_appearance = appearance;
            cx.notify();
        }
    }

    /// Returns `true` when the font picker dropdown is currently open.
    #[must_use]
    pub fn has_open_overlay(&self) -> bool {
        self.font_dropdown_open
    }

    /// Closes the font picker dropdown if open.
    pub fn dismiss_overlay(&mut self, cx: &mut Context<Self>) {
        if self.font_dropdown_open {
            self.font_dropdown_open = false;
            self.font_query.clear();
            self.font_search.update(cx, TextInput::clear);
            cx.notify();
        }
    }

    fn select_font(&mut self, font_family: String, cx: &mut Context<Self>) {
        self.font_dropdown_open = false;
        self.font_query.clear();
        self.font_search.update(cx, TextInput::clear);
        if self.config.font_family == font_family {
            cx.notify();
        } else {
            self.config.font_family = font_family;
            self.apply_and_persist(cx);
        }
    }

    fn step_font_size(&mut self, delta: f32, cx: &mut Context<Self>) {
        let next = sanitize_font_size((self.config.font_size + delta).round());
        if (next - self.config.font_size).abs() > f32::EPSILON {
            self.config.font_size = next;
            self.apply_and_persist(cx);
        }
    }

    fn apply_and_persist(&mut self, cx: &mut Context<Self>) {
        self.config = self.config.clone().sanitized();
        if let Err(err) = save_config_to(&self.config_path, &self.config) {
            cx.emit(ErrorToastEvent(err.to_string()));
        }
        cx.emit(SettingsChangedEvent(self.config.clone()));
        cx.notify();
    }

    fn format_font_size(size: f32) -> String {
        if (size.fract()).abs() < 0.05 {
            format!("{size:.0} px")
        } else {
            format!("{size:.1} px")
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
                    .child(icon_svg(ICON_SETTINGS, 16.0, theme::accent()))
                    .child(
                        div()
                            .text_size(theme::text_px(14.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::fg())
                            .child("Settings"),
                    ),
            )
            .child(action_button(
                "settings-reset-defaults",
                "Reset Defaults",
                ButtonVariant::Secondary,
                ButtonWidth::Auto,
                false,
                cx.listener(|this, _evt, _window, cx| {
                    this.font_dropdown_open = false;
                    this.config = Config::default();
                    this.apply_and_persist(cx);
                }),
            ))
            .into_any_element()
    }

    fn render_appearance_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_stretch()
            .gap(px(8.0));

        for (idx, mode) in AppearanceMode::ALL.into_iter().enumerate() {
            let is_active = self.config.appearance == mode;
            let (bg, border_color, border_w) = if is_active {
                (theme::surface_active(), theme::border_active(), px(1.5))
            } else {
                (theme::surface_elevated(), theme::border(), px(1.0))
            };

            let mut card = div()
                .id(("settings-appearance", idx))
                .flex_1()
                .min_w_0()
                .p(px(12.0))
                .bg(bg)
                .border(border_w)
                .border_color(border_color)
                .rounded_none()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(theme::text_px(12.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::fg())
                        .child(mode.label()),
                )
                .child(
                    div()
                        .text_size(theme::text_px(9.0))
                        .text_color(theme::fg_muted())
                        .child(mode.description()),
                );

            if !is_active {
                card =
                    card.cursor_pointer()
                        .on_click(cx.listener(move |this, _evt, _window, cx| {
                            this.config.appearance = mode;
                            this.apply_and_persist(cx);
                        }));
            }

            row = row.child(card);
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
            .child(section_header("APPEARANCE", None))
            .child(row)
            .into_any_element()
    }

    fn render_colorscheme_card(
        &self,
        index: usize,
        scheme: ColorScheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_active = self.config.colorscheme == scheme;
        let palette = ThemePalette::for_scheme(scheme, self.resolved_appearance);
        let [base_color, surface_color, text_color, accent_color] = palette.preview_swatches();
        let (bg, border_color, border_w) = if is_active {
            (theme::surface_active(), theme::border_active(), px(1.5))
        } else {
            (theme::surface_elevated(), theme::border(), px(1.0))
        };

        let swatches = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .border_1()
            .border_color(theme::border())
            .p(px(2.0))
            .bg(base_color)
            .flex_shrink_0()
            .child(div().size(px(10.0)).bg(base_color).rounded_none())
            .child(div().size(px(10.0)).bg(surface_color).rounded_none())
            .child(div().size(px(10.0)).bg(text_color).rounded_none())
            .child(div().size(px(10.0)).bg(accent_color).rounded_none());

        let mut card = div()
            .id(("settings-colorscheme", index))
            .w_full()
            .min_w_0()
            .p(px(12.0))
            .bg(bg)
            .border(border_w)
            .border_color(border_color)
            .rounded_none()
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
                    .child(
                        div()
                            .text_size(theme::text_px(11.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::fg())
                            .truncate()
                            .child(scheme.label()),
                    )
                    .child(
                        div()
                            .text_size(theme::text_px(9.0))
                            .text_color(theme::fg_muted())
                            .child(scheme.variant_label(self.resolved_appearance)),
                    ),
            )
            .child(swatches);

        if !is_active {
            card = card
                .cursor_pointer()
                .on_click(cx.listener(move |this, _evt, _window, cx| {
                    this.config.colorscheme = scheme;
                    this.apply_and_persist(cx);
                }));
        }

        card.into_any_element()
    }

    fn render_colorscheme_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let right =
            (!self.config.colors.is_empty()).then(|| badge("CUSTOM OVERRIDES", BadgeTone::Warning));

        let mut grid = div().w_full().grid().grid_cols(2).gap(px(8.0));
        for (idx, scheme) in ColorScheme::ALL.into_iter().enumerate() {
            grid = grid.child(self.render_colorscheme_card(idx, scheme, cx));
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
            .child(section_header("COLORSCHEME", right))
            .child(grid)
            .into_any_element()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "typography card keeps font family dropdown trigger, anchored search panel, and font size stepper cohesive"
    )]
    fn render_typography_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut trigger_wrap = div().relative().flex_shrink_0().child(
            div()
                .id("settings-font-trigger")
                .w(px(230.0))
                .px(px(10.0))
                .py(px(6.0))
                .bg(theme::surface_elevated())
                .border_1()
                .border_color(if self.font_dropdown_open {
                    theme::border_active()
                } else {
                    theme::border()
                })
                .rounded_none()
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .on_click(cx.listener(|this, _evt, window, cx| {
                    this.font_dropdown_open = !this.font_dropdown_open;
                    if this.font_dropdown_open {
                        this.font_query.clear();
                        this.font_search.update(cx, |input, cx| {
                            input.clear(cx);
                            input.focus(window, cx);
                        });
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(theme::text_px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::fg())
                        .truncate()
                        .child(self.config.font_family.clone()),
                )
                .child(icon_svg(ICON_CHEVRON_DOWN, 12.0, theme::fg_muted())),
        );

        if self.font_dropdown_open {
            let filtered = filter_font_names(&self.available_fonts, &self.font_query);
            let mut options = div().w_full().flex().flex_col();

            if filtered.is_empty() {
                options = options.child(
                    div()
                        .flex_shrink_0()
                        .px(px(10.0))
                        .py(px(8.0))
                        .text_size(theme::text_px(10.0))
                        .text_color(theme::fg_muted())
                        .child("No matching fonts"),
                );
            } else {
                for (idx, name) in filtered.into_iter().enumerate() {
                    let is_selected = self.config.font_family == name;
                    let owned = name.to_owned();
                    options = options.child(
                        div()
                            .id(("settings-font-option", idx))
                            .w_full()
                            .flex_shrink_0()
                            .px(px(10.0))
                            .py(px(6.0))
                            .cursor_pointer()
                            .bg(if is_selected {
                                theme::surface_active()
                            } else {
                                theme::surface()
                            })
                            .text_size(theme::text_px(10.0))
                            .font_weight(if is_selected {
                                FontWeight::BOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_selected {
                                theme::accent()
                            } else {
                                theme::fg()
                            })
                            .on_click(cx.listener(move |this, _evt, _window, cx| {
                                this.select_font(owned.clone(), cx);
                            }))
                            .child(div().w_full().min_w_0().truncate().child(name.to_owned())),
                    );
                }
            }

            let list = div()
                .id("settings-font-list")
                .w_full()
                .max_h(px(200.0))
                .overflow_y_scroll()
                .child(options);

            trigger_wrap = trigger_wrap.child(
                div().absolute().right_0().top_0().size_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::BottomRight)
                            .offset(point(px(0.0), px(-4.0)))
                            .snap_to_window_with_margin(px(8.0))
                            .child(
                                div()
                                    .id("settings-font-dropdown")
                                    .occlude()
                                    .w(px(280.0))
                                    .p(px(8.0))
                                    .bg(theme::surface())
                                    .border_1()
                                    .border_color(theme::border())
                                    .shadow_md()
                                    .rounded_none()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .on_mouse_down_out(cx.listener(|this, _evt, _window, cx| {
                                        this.dismiss_overlay(cx);
                                    }))
                                    .child(self.font_search.clone())
                                    .child(list),
                            ),
                    )
                    .with_priority(2),
                ),
            );
        }

        let at_min = self.config.font_size <= MIN_FONT_SIZE + f32::EPSILON;
        let at_max = self.config.font_size >= MAX_FONT_SIZE - f32::EPSILON;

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
            .child(section_header("TYPOGRAPHY", None))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(theme::text_px(11.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::fg())
                                    .child("Font Family"),
                            )
                            .child(
                                div()
                                    .text_size(theme::text_px(9.0))
                                    .text_color(theme::fg_muted())
                                    .child("Choose any installed system font"),
                            ),
                    )
                    .child(trigger_wrap),
            )
            .child(div().w_full().h(px(1.0)).bg(theme::border()))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(theme::text_px(11.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::fg())
                                    .child("Font Size"),
                            )
                            .child(
                                div()
                                    .text_size(theme::text_px(9.0))
                                    .text_color(theme::fg_muted())
                                    .child(format!(
                                        "Base UI text size ({MIN_FONT_SIZE:.0}–{MAX_FONT_SIZE:.0} px)"
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(action_button(
                                "settings-font-dec",
                                "-",
                                ButtonVariant::Secondary,
                                ButtonWidth::Fixed(28),
                                at_min,
                                cx.listener(|this, _evt, _window, cx| {
                                    this.step_font_size(-FONT_SIZE_STEP, cx);
                                }),
                            ))
                            .child(
                                div()
                                    .w(px(58.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(theme::text_px(11.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::fg())
                                    .child(Self::format_font_size(self.config.font_size)),
                            )
                            .child(action_button(
                                "settings-font-inc",
                                "+",
                                ButtonVariant::Secondary,
                                ButtonWidth::Fixed(28),
                                at_max,
                                cx.listener(|this, _evt, _window, cx| {
                                    this.step_font_size(FONT_SIZE_STEP, cx);
                                }),
                            )),
                    ),
            )
            .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(Self::render_header(cx))
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(self.render_appearance_section(cx))
                    .child(self.render_colorscheme_section(cx))
                    .child(self.render_typography_section(cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use crate::ui::settings_view::filter_font_names;

    #[test]
    fn filters_font_names_case_insensitively() {
        let fonts = vec![
            "Fira Code".to_owned(),
            "Inter".to_owned(),
            "JetBrainsMono Nerd Font".to_owned(),
            "Noto Sans".to_owned(),
        ];

        assert_eq!(filter_font_names(&fonts, "").len(), 4);
        assert_eq!(filter_font_names(&fonts, "   ").len(), 4);
        assert_eq!(
            filter_font_names(&fonts, "mono"),
            vec!["JetBrainsMono Nerd Font"]
        );
        assert_eq!(filter_font_names(&fonts, "FIRA"), vec!["Fira Code"]);
        assert_eq!(filter_font_names(&fonts, "missing"), [] as [&str; 0]);
    }
}
