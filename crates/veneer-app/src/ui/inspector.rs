//! Right-hand inspector: tabs with grouped cards, and the fixed footer.

use gpui_kit::component::input::Input;
use gpui_kit::component::slider::Slider;
use gpui_kit::component::switch::Switch;
use gpui_kit::prelude::*;
use gpui_kit::*;
use veneer_core::{
    Backdrop, BarEdge, BorderStyle, CaptionStyle, CornerStyle, CursorSpec, CursorStyle,
    LockCategory, Preset, Rgb, SearchMode, SettingKey, Slot, SystemLook, TaskbarAlign,
    WallpaperSpec,
};

use std::sync::Arc;

use super::widgets::{ClickHandler, Segment, card, hairline, icon, overline, segmented, tip};
use crate::app::{Knob, Tab, VeneerApp};
use crate::theme;

pub const INSPECTOR_W: f32 = 380.0;

const SWATCHES: [u32; 10] = [
    0x0A84FF, 0xFF2D55, 0x7FD3FF, 0x6B7B6E, 0xFF9F0A, 0x30D158, 0xBF5AF2, 0xFF00A0, 0x88C0D0,
    0xFFD60A,
];

/// Colours offered for cursor fill and outline, besides the preset's accent.
const CURSOR_COLORS: [u32; 8] = [
    0x000000, 0xFFFFFF, 0x2E3440, 0x333333, 0x3A3F3B, 0x0B0B14, 0xF2F0EA, 0xFF2D55,
];

/// Colours offered for window borders and title bars, besides the preset's accent.
const WINDOW_COLORS: [u32; 8] = [
    0x000080, 0x2E3440, 0x1E1E1E, 0x000000, 0xFFFFFF, 0xF2F0EA, 0xFF2D55, 0x0A84FF,
];

/// `colors` (as `0xRRGGBB`) followed by the preset's accent.
fn palette(colors: &[u32], accent: Rgb) -> Vec<Rgb> {
    colors
        .iter()
        .map(|hex| Rgb((hex >> 16) as u8, (hex >> 8) as u8, *hex as u8))
        .chain([accent])
        .collect()
}

/// The choices of a window border or title bar row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowColorChoice {
    Default,
    None,
    Accent,
    Custom,
}

fn border_choice(b: BorderStyle) -> WindowColorChoice {
    match b {
        BorderStyle::Default => WindowColorChoice::Default,
        BorderStyle::None => WindowColorChoice::None,
        BorderStyle::Accent => WindowColorChoice::Accent,
        BorderStyle::Color(_) => WindowColorChoice::Custom,
    }
}

fn caption_choice(c: CaptionStyle) -> WindowColorChoice {
    match c {
        CaptionStyle::Default => WindowColorChoice::Default,
        CaptionStyle::Accent => WindowColorChoice::Accent,
        CaptionStyle::Color(_) => WindowColorChoice::Custom,
    }
}

/// "Custom" keeps the colour already picked, or starts from the accent.
fn set_border_choice(p: &mut Preset, choice: WindowColorChoice) {
    p.windows.border = match (choice, p.windows.border) {
        (WindowColorChoice::Default, _) => BorderStyle::Default,
        (WindowColorChoice::None, _) => BorderStyle::None,
        (WindowColorChoice::Accent, _) => BorderStyle::Accent,
        (WindowColorChoice::Custom, BorderStyle::Color(c)) => BorderStyle::Color(c),
        (WindowColorChoice::Custom, _) => BorderStyle::Color(p.look.accent),
    };
}

fn set_caption_choice(p: &mut Preset, choice: WindowColorChoice) {
    p.windows.caption = match (choice, p.windows.caption) {
        (WindowColorChoice::Default | WindowColorChoice::None, _) => CaptionStyle::Default,
        (WindowColorChoice::Accent, _) => CaptionStyle::Accent,
        (WindowColorChoice::Custom, CaptionStyle::Color(c)) => CaptionStyle::Color(c),
        (WindowColorChoice::Custom, _) => CaptionStyle::Color(p.look.accent),
    };
}

/// The choices of the cursor style row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CursorChoice {
    Keep,
    Windows,
    Style(CursorStyle),
}

impl CursorChoice {
    fn of(spec: &CursorSpec) -> CursorChoice {
        match spec {
            CursorSpec::Keep => CursorChoice::Keep,
            CursorSpec::WindowsDefault => CursorChoice::Windows,
            CursorSpec::Generated { style, .. } => CursorChoice::Style(*style),
        }
    }
}

/// A generated set of `style`, keeping the colours of the current one (black on white, accent
/// from the look, when there is none yet).
pub fn cursor_spec_for(look: &SystemLook, style: CursorStyle) -> CursorSpec {
    match &look.cursor {
        CursorSpec::Generated {
            fill,
            outline,
            accent,
            ..
        } => CursorSpec::Generated {
            style,
            fill: *fill,
            outline: *outline,
            accent: *accent,
        },
        _ => CursorSpec::Generated {
            style,
            fill: Rgb(0, 0, 0),
            outline: Rgb(255, 255, 255),
            accent: look.accent,
        },
    }
}

fn set_cursor_choice(p: &mut Preset, choice: CursorChoice) {
    p.look.cursor = match choice {
        CursorChoice::Keep => CursorSpec::Keep,
        CursorChoice::Windows => CursorSpec::WindowsDefault,
        CursorChoice::Style(style) => cursor_spec_for(&p.look, style),
    };
}

impl VeneerApp {
    fn slider_row(&self, knob: Knob, p: &Preset) -> Div {
        let state = &self
            .sliders
            .iter()
            .find(|(k, _)| *k == knob)
            .expect("slider")
            .1;
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .py(px(6.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_baseline()
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme::color(theme::TEXT))
                            .child(self.tr(knob.name_key())),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::color(theme::TEXT_2))
                            .child(knob.label(knob.get(p))),
                    ),
            )
            .child(Slider::new(state))
    }

    fn switch_row(
        &self,
        id: &'static str,
        label: &str,
        checked: bool,
        accent: Hsla,
        cx: &mut Context<Self>,
        set: fn(&mut Preset, bool),
    ) -> Div {
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .min_h(px(36.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.))
                    .text_color(theme::color(theme::TEXT))
                    .child(label.to_string()),
            )
            .child(
                Switch::new(id)
                    .checked(checked)
                    .color(accent)
                    .on_change(cx.listener(move |this, v: &bool, _, cx| {
                        let v = *v;
                        this.edit_preset(true, cx, |p| set(p, v));
                    })),
            )
    }

    /// Label above a segmented control (long Vietnamese labels need the room).
    fn choice_row<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        label: &str,
        current: T,
        options: &[(T, &str)],
        cx: &mut Context<Self>,
        set: fn(&mut Preset, T),
    ) -> Div {
        let segments: Vec<Segment> = options
            .iter()
            .map(|(value, name)| {
                let value = *value;
                let handler: ClickHandler =
                    Box::new(cx.listener(move |this, _, _, cx| {
                        this.edit_preset(true, cx, |p| set(p, value))
                    }));
                Segment {
                    label: self.tr(name).into(),
                    selected: value == current,
                    on_click: handler,
                }
            })
            .collect();
        // Four options do not fit one row in the inspector (long Vietnamese labels): two rows.
        let controls: Vec<Div> = if segments.len() > 3 {
            let mut first = segments;
            let second = first.split_off(2);
            vec![
                segmented(id, first, 32., true),
                segmented("choice-row-2", second, 32., true),
            ]
        } else {
            vec![segmented(id, segments, 32., true)]
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .py(px(6.))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme::color(theme::TEXT))
                    .child(label.to_string()),
            )
            .children(controls)
    }

    /// Why a row cannot be changed right now: its keys are protected by Windows (with a button
    /// to the matching Windows settings page), or `other` (a tooltip key).
    fn lock_reason(
        &self,
        keys: &[SettingKey],
        settings_page: bool,
        other: Option<&str>,
    ) -> Option<(String, bool)> {
        if self.is_protected(keys) {
            Some((self.tr("ui.protected_tip"), settings_page))
        } else {
            other.map(|k| (self.tr(k), false))
        }
    }

    /// Dims `row` and blocks it when `why` is set; the tooltip says why.
    fn guard(&self, id: &'static str, row: Div, why: Option<(String, bool)>) -> Div {
        let Some((tip_text, settings_button)) = why else {
            return row;
        };
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .opacity(0.45)
                    .child(row)
                    .child(
                        div()
                            .id(id)
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .occlude()
                            .tooltip(tip(tip_text)),
                    ),
            )
            .when(settings_button, |d| {
                d.child(
                    div()
                        .id((id, 1usize))
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::color(theme::SURFACE_3)))
                        .tooltip(tip(self.tr("ui.open_settings_tip")))
                        .on_click(|_, _, _| veneer_win::open_uri("ms-settings:taskbar"))
                        .child(icon("external-link", 14., theme::color(theme::TEXT_2))),
                )
            })
    }

    /// A switch bound to `Settings` rather than the preset.
    fn settings_switch(
        &self,
        id: &'static str,
        label: String,
        checked: bool,
        accent: Hsla,
        cx: &mut Context<Self>,
        on_set: fn(&mut Self, bool, &mut Context<Self>),
    ) -> Div {
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .min_h(px(36.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.))
                    .text_color(theme::color(theme::TEXT))
                    .child(label),
            )
            .child(
                Switch::new(id)
                    .checked(checked)
                    .color(accent)
                    .on_change(cx.listener(move |this, v: &bool, _, cx| on_set(this, *v, cx))),
            )
    }

    fn note(&self, key: &str) -> Div {
        div()
            .w_full()
            .flex()
            .flex_row()
            .gap(px(8.))
            .px(px(4.))
            .child(icon("info", 14., theme::color(theme::TEXT_3)).mt(px(1.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.))
                    .text_color(theme::color(theme::TEXT_3))
                    .child(self.tr(key)),
            )
    }

    /// Wide quiet button inside a card.
    fn card_button(
        &self,
        id: &'static str,
        glyph: &str,
        label: String,
        on_click: ClickHandler,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .w_full()
            .h(px(36.))
            .px(px(12.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .rounded(px(10.))
            .bg(theme::color(theme::SURFACE_3))
            .cursor_pointer()
            .hover(|s| s.opacity(0.85))
            .on_click(on_click)
            .child(icon(glyph, 14., theme::color(theme::TEXT_3)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(theme::color(theme::TEXT))
                    .child(label),
            )
    }

    /// Where the wallpaper comes from: the preset, the user's picture, or the one already on
    /// the PC (the "Wallpaper" lock of "Keep mine").
    fn wallpaper_card(&self, p: &Preset, cx: &mut Context<Self>) -> Div {
        #[derive(PartialEq)]
        enum Source {
            Preset,
            Mine,
            Keep,
        }
        let own = self
            .settings
            .presets
            .get(&p.id)
            .and_then(|o| o.wallpaper.as_ref());
        let source = if self.settings.locked.contains(&LockCategory::Wallpaper) {
            Source::Keep
        } else if own.is_some() {
            Source::Mine
        } else {
            Source::Preset
        };
        let has_own = own.is_some();
        let segment = |label: &str, on: bool, handler: ClickHandler| Segment {
            label: self.tr(label).into(),
            selected: on,
            on_click: handler,
        };
        let segments = vec![
            segment(
                "opt.wall_preset",
                source == Source::Preset,
                Box::new(cx.listener(|this, _, _, cx| this.follow_preset_wallpaper(cx))),
            ),
            segment(
                "opt.wall_mine",
                source == Source::Mine,
                Box::new(cx.listener(move |this, _, _, cx| {
                    if has_own {
                        this.use_own_wallpaper(cx);
                    } else {
                        this.choose_wallpaper(cx);
                    }
                })),
            ),
            segment(
                "opt.wall_keep",
                source == Source::Keep,
                Box::new(cx.listener(|this, _, _, cx| {
                    this.toggle_lock(LockCategory::Wallpaper, true, cx)
                })),
            ),
        ];
        let mut card = card(&self.tr("card.wallpaper")).child(segmented(
            "wallpaper-source",
            segments,
            32.,
            true,
        ));
        card = match (&source, own) {
            (Source::Keep, _) => card.child(self.note("wall.note_keep")),
            (Source::Mine, Some(WallpaperSpec::File { path })) => {
                let file = std::path::Path::new(path)
                    .file_name()
                    .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
                card.child(self.card_button(
                    "wallpaper-choose",
                    "palette",
                    format!("{file} · {}", self.tr("wall.choose")),
                    Box::new(cx.listener(|this, _, _, cx| this.choose_wallpaper(cx))),
                ))
            }
            _ => card.child(self.note("wall.note_preset")),
        };
        card.child(div().h(px(4.)))
            .child(self.card_button(
                "wallpaper-accent",
                "sparkles",
                self.tr("wall.accent"),
                Box::new(cx.listener(|this, _, _, cx| this.accent_from_wallpaper(cx))),
            ))
            .child(self.card_button(
                "wallpaper-save",
                "layers",
                self.tr("wall.save"),
                Box::new(cx.listener(|this, _, window, cx| this.open_save_as(window, cx))),
            ))
    }

    fn render_accent_card(&self, p: &Preset, cx: &mut Context<Self>) -> Div {
        let base_accent = self.presets[self.selected].look.accent;
        let dot = |ix: usize, c: Rgb, dashed: bool, cx: &mut Context<Self>| {
            let on = c == p.look.accent;
            div()
                .id(("swatch", ix))
                .size(px(30.))
                .p(px(2.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(if on {
                    theme::color(theme::TEXT)
                } else {
                    gpui_kit::transparent_black()
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_preset(true, cx, |p| p.look.accent = c)
                }))
                .child(
                    div()
                        .size(px(22.))
                        .rounded_full()
                        .bg(theme::rgb_to_hsla(c))
                        .when(dashed, |d| {
                            d.border_1()
                                .border_dashed()
                                .border_color(theme::color(theme::TEXT_2))
                        }),
                )
        };
        let mut dots: Vec<_> = SWATCHES
            .iter()
            .enumerate()
            .map(|(i, hex)| {
                dot(
                    i,
                    Rgb((hex >> 16) as u8, (hex >> 8) as u8, *hex as u8),
                    false,
                    cx,
                )
            })
            .collect();
        dots.push(dot(SWATCHES.len(), base_accent, true, cx));
        card(&self.tr("card.accent")).child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.))
                .children(dots),
        )
    }

    /// Only the bottom edge is real: Windows 11 cannot move its taskbar. The other edges belong
    /// to the Veneer Bar and are dimmed until it exists.
    fn edge_picker(&self, accent: Hsla, cx: &mut Context<Self>) -> Div {
        let (w, h, hit) = (120.0, 72.0, 20.0);
        let line = |edge: BarEdge, id: &'static str, cx: &mut Context<Self>| {
            let on = edge == BarEdge::Bottom;
            let thick = if on { 6.0 } else { 4.0 };
            let vertical = edge.is_vertical();
            let mut hit_area = div()
                .id(id)
                .group(id)
                .absolute()
                .flex()
                .items_center()
                .justify_center();
            hit_area = match edge {
                BarEdge::Top => hit_area.top_0().left(px(hit)).right(px(hit)).h(px(hit)),
                BarEdge::Bottom => hit_area.bottom_0().left(px(hit)).right(px(hit)).h(px(hit)),
                BarEdge::Left => hit_area.left_0().top(px(hit)).bottom(px(hit)).w(px(hit)),
                BarEdge::Right => hit_area.right_0().top(px(hit)).bottom(px(hit)).w(px(hit)),
            };
            let mut bar = div().rounded_full().bg(if on {
                accent
            } else {
                theme::color(theme::BORDER_STRONG)
            });
            bar = if vertical {
                bar.w(px(thick)).h_full()
            } else {
                bar.h(px(thick)).w_full()
            };
            if on {
                hit_area
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit_preset(true, cx, |p| p.shell.bar.edge = edge)
                    }))
                    .child(bar)
            } else {
                hit_area
                    .cursor_default()
                    .opacity(0.4)
                    .tooltip(tip(self.tr("ui.soon_bar")))
                    .child(bar)
            }
        };
        div()
            .relative()
            .w(px(w))
            .h(px(h))
            .rounded(px(6.))
            .bg(theme::color(theme::STAGE))
            .child(line(BarEdge::Top, "edge-top", cx))
            .child(line(BarEdge::Bottom, "edge-bottom", cx))
            .child(line(BarEdge::Left, "edge-left", cx))
            .child(line(BarEdge::Right, "edge-right", cx))
    }

    /// A card of controls that do nothing yet: folded by default, and when opened it is for
    /// looking only (dimmed, and clicks stop at an overlay).
    fn soon_card(
        &self,
        id: &'static str,
        title_key: &str,
        open: bool,
        toggle: fn(&mut Self),
        body: Vec<Div>,
        cx: &mut Context<Self>,
    ) -> Div {
        let header = div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                toggle(this);
                cx.notify();
            }))
            .child(icon("lock", 13., theme::color(theme::TEXT_3)))
            .child(overline(&self.tr(title_key)).flex_1().min_w_0().truncate())
            .child(icon(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                14.,
                theme::color(theme::TEXT_3),
            ));
        let mut c = div()
            .w_full()
            .p(px(16.))
            .rounded(px(12.))
            .bg(theme::color(theme::SURFACE_2))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(header);
        if open {
            c = c.child(
                div()
                    .relative()
                    .mt(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .opacity(0.45)
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .children(body),
                    )
                    .child(
                        div()
                            .id((id, 1usize))
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .occlude()
                            .tooltip(tip(self.tr("ui.soon_tip"))),
                    ),
            );
        }
        c
    }

    /// Other apps' windows: corners, border, title bar and backdrop, applied by the tray agent.
    fn windows_card(&self, p: &Preset, accent: Hsla, cx: &mut Context<Self>) -> Div {
        use WindowColorChoice as C;
        let w = p.windows;
        let corners = self.choice_row(
            "win-corners",
            &self.tr("choice.win_corners"),
            w.corners,
            &[
                (CornerStyle::Default, "opt.win_default"),
                (CornerStyle::Square, "opt.win_square"),
                (CornerStyle::Small, "opt.win_small"),
                (CornerStyle::Round, "opt.win_round"),
            ],
            cx,
            |p, v| p.windows.corners = v,
        );
        let border = self.choice_row(
            "win-border",
            &self.tr("choice.win_border"),
            border_choice(w.border),
            &[
                (C::Default, "opt.win_default"),
                (C::None, "opt.win_none"),
                (C::Accent, "opt.win_accent"),
                (C::Custom, "opt.win_custom"),
            ],
            cx,
            set_border_choice,
        );
        let caption = self.choice_row(
            "win-caption",
            &self.tr("choice.win_caption"),
            caption_choice(w.caption),
            &[
                (C::Default, "opt.win_default"),
                (C::Accent, "opt.win_accent"),
                (C::Custom, "opt.win_custom"),
            ],
            cx,
            set_caption_choice,
        );
        let backdrop = self.choice_row(
            "win-backdrop",
            &self.tr("choice.win_backdrop"),
            w.backdrop,
            &[
                (Backdrop::Default, "opt.win_default"),
                (Backdrop::None, "opt.win_none"),
                (Backdrop::Mica, "opt.win_mica"),
                (Backdrop::Acrylic, "opt.win_acrylic"),
                (Backdrop::Tabbed, "opt.win_tabbed"),
            ],
            cx,
            |p, v| p.windows.backdrop = v,
        );
        let mut card = card(&self.tr("card.windows")).child(corners).child(border);
        if let BorderStyle::Color(c) = w.border {
            card = card.child(self.color_row(
                "win-border-color",
                &self.tr("win.color_border"),
                palette(&WINDOW_COLORS, p.look.accent),
                c,
                cx,
                |p, c| p.windows.border = BorderStyle::Color(c),
            ));
        }
        card = card.child(caption);
        if let CaptionStyle::Color(c) = w.caption {
            card = card.child(self.color_row(
                "win-caption-color",
                &self.tr("win.color_caption"),
                palette(&WINDOW_COLORS, p.look.accent),
                c,
                cx,
                |p, c| p.windows.caption = CaptionStyle::Color(c),
            ));
        }
        card.child(backdrop)
            .child(hairline())
            .child(self.switch_row(
                "win-dark-title",
                &self.tr("sw.win_dark_title"),
                w.dark_title,
                accent,
                cx,
                |p, v| p.windows.dark_title = v,
            ))
            .child(div().pt(px(8.)).child(self.note("win.note")))
    }

    fn tab_look(&self, p: &Preset, accent: Hsla, cx: &mut Context<Self>) -> Vec<Div> {
        vec![
            self.wallpaper_card(p, cx),
            self.render_accent_card(p, cx),
            self.windows_card(p, accent, cx),
            self.soon_card(
                "soon-dock",
                "card.soon_dock",
                self.dock_soon_open,
                |this| this.dock_soon_open = !this.dock_soon_open,
                vec![
                    self.slider_row(Knob::Radius, p),
                    self.slider_row(Knob::Shadow, p),
                    self.slider_row(Knob::Blur, p),
                    self.slider_row(Knob::Opacity, p),
                    self.slider_row(Knob::Glow, p),
                ],
                cx,
            ),
            self.note("ui.note_engine"),
        ]
    }

    fn tab_taskbar(&self, p: &Preset, accent: Hsla, cx: &mut Context<Self>) -> Vec<Div> {
        let bar = p.shell.bar;
        let align = self.guard(
            "g-align",
            self.choice_row(
                "bar-align",
                &self.tr("choice.align"),
                p.look.taskbar_align,
                &[
                    (TaskbarAlign::Left, "opt.left"),
                    (TaskbarAlign::Center, "opt.center"),
                ],
                cx,
                |p, v| p.look.taskbar_align = v,
            ),
            self.lock_reason(&[SettingKey::TaskbarAl], true, None),
        );
        let search = self.choice_row(
            "search",
            &self.tr("choice.search"),
            p.look.search,
            &[
                (SearchMode::Hidden, "opt.hidden"),
                (SearchMode::Icon, "opt.icon"),
                (SearchMode::Box, "opt.box"),
                (SearchMode::IconLabel, "opt.icon_label"),
            ],
            cx,
            |p, v| p.look.search = v,
        );
        vec![
            card(&self.tr("card.position"))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(16.))
                        .pb(px(8.))
                        // The picker keeps its size; a long hint wraps instead of squeezing it.
                        .child(div().flex_none().child(self.edge_picker(accent, cx)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(theme::color(theme::TEXT_2))
                                        .child(self.tr("ui.edge_hint")),
                                )
                                .child(
                                    div().flex().flex_row().child(
                                        div()
                                            .h(px(20.))
                                            .px(px(8.))
                                            .flex()
                                            .items_center()
                                            .rounded_full()
                                            .bg(theme::color(theme::SURFACE_3))
                                            .text_size(px(11.))
                                            .text_color(theme::color(theme::TEXT_3))
                                            .child(self.tr("ui.soon_bar")),
                                    ),
                                ),
                        ),
                )
                .child(align),
            card(&self.tr("card.behavior"))
                .child(self.guard(
                    "g-autohide",
                    self.switch_row(
                        "autohide",
                        &self.tr("sw.autohide"),
                        p.look.taskbar_autohide,
                        accent,
                        cx,
                        |p, v| p.look.taskbar_autohide = v,
                    ),
                    self.lock_reason(&[SettingKey::TaskbarAutohide], true, None),
                ))
                .child(hairline())
                .child(self.guard(
                    "g-search",
                    search,
                    self.lock_reason(&[SettingKey::SearchMode], true, None),
                ))
                .child(hairline())
                .child(self.guard(
                    "g-taskview",
                    self.switch_row(
                        "taskview",
                        &self.tr("sw.taskview"),
                        p.look.show_task_view,
                        accent,
                        cx,
                        |p, v| p.look.show_task_view = v,
                    ),
                    self.lock_reason(&[SettingKey::ShowTaskView], true, None),
                ))
                .child(hairline())
                .child(self.guard(
                    "g-widgets",
                    self.switch_row(
                        "widgets",
                        &self.tr("sw.widgets"),
                        p.look.show_widgets,
                        accent,
                        cx,
                        |p, v| p.look.show_widgets = v,
                    ),
                    self.lock_reason(&[SettingKey::TaskbarDa], true, None),
                )),
            self.soon_card(
                "soon-bar",
                "card.soon_bar",
                self.bar_soon_open,
                |this| this.bar_soon_open = !this.bar_soon_open,
                vec![
                    self.slider_row(Knob::Thickness, p),
                    self.slider_row(Knob::Length, p),
                    self.slider_row(Knob::IconSize, p),
                    self.slider_row(Knob::Margin, p),
                    hairline(),
                    self.switch_row(
                        "floating",
                        &self.tr("sw.floating"),
                        bar.floating,
                        accent,
                        cx,
                        |p, v| p.shell.bar.floating = v,
                    ),
                    hairline(),
                    self.switch_row(
                        "veneer-bar",
                        &self.tr("sw.veneer_bar"),
                        bar.use_veneer_bar,
                        accent,
                        cx,
                        |p, v| p.shell.bar.use_veneer_bar = v,
                    ),
                ],
                cx,
            ),
            self.note("ui.note_taskbar"),
        ]
    }

    fn tab_system(
        &self,
        p: &Preset,
        accent: Hsla,
        cursor_images: &[Arc<Image>],
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let look = &p.look;
        let dark = look.apps_mode == veneer_core::ThemeMode::Dark;
        vec![
            card(&self.tr("card.appearance"))
                .child(self.guard(
                    "g-dark",
                    self.switch_row("dark", &self.tr("sw.dark"), dark, accent, cx, |p, v| {
                        let m = if v {
                            veneer_core::ThemeMode::Dark
                        } else {
                            veneer_core::ThemeMode::Light
                        };
                        p.look.apps_mode = m;
                        p.look.system_mode = m;
                    }),
                    self.lock_reason(
                        &[SettingKey::AppsLight, SettingKey::SystemLight],
                        false,
                        None,
                    ),
                ))
                .child(hairline())
                .child(self.guard(
                    "g-transparency",
                    self.switch_row(
                        "transparency",
                        &self.tr("sw.transparency"),
                        look.transparency,
                        accent,
                        cx,
                        |p, v| p.look.transparency = v,
                    ),
                    self.lock_reason(&[SettingKey::EnableTransparency], false, None),
                ))
                .child(hairline())
                .child(self.switch_row(
                    "animations",
                    &self.tr("sw.animations"),
                    look.animations,
                    accent,
                    cx,
                    |p, v| p.look.animations = v,
                )),
            card(&self.tr("card.accent_placement"))
                .child(self.guard(
                    "g-acc-taskbar",
                    self.switch_row(
                        "acc-taskbar",
                        &self.tr("sw.acc_taskbar"),
                        look.accent_on_taskbar,
                        accent,
                        cx,
                        |p, v| p.look.accent_on_taskbar = v,
                    ),
                    self.lock_reason(
                        &[SettingKey::ColorPrevalenceTaskbar],
                        false,
                        if look.system_mode == veneer_core::ThemeMode::Light {
                            Some("ui.accent_dark_only")
                        } else {
                            None
                        },
                    ),
                ))
                .child(hairline())
                .child(self.guard(
                    "g-acc-title",
                    self.switch_row(
                        "acc-title",
                        &self.tr("sw.acc_title"),
                        look.accent_on_title_bars,
                        accent,
                        cx,
                        |p, v| p.look.accent_on_title_bars = v,
                    ),
                    self.lock_reason(&[SettingKey::ColorPrevalenceTitleBars], false, None),
                )),
            self.cursors_card(p, cursor_images, cx),
            self.keep_card(accent, cx),
            self.schedule_card(accent, cx),
            self.exclude_card(accent, cx),
            div().flex().flex_row().child(
                div()
                    .id("reset-preset")
                    .h(px(32.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(theme::color(theme::TEXT_2))
                    .hover(|s| {
                        s.bg(theme::color(theme::SURFACE_2))
                            .text_color(theme::color(theme::TEXT))
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.reset_to_preset(window, cx)))
                    .child(icon("rotate-ccw", 14., theme::color(theme::TEXT_3)))
                    .child(self.tr("ui.reset_preset")),
            ),
            card(&self.tr("card.diagnostics"))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::color(theme::TEXT_3))
                        .child(self.tr("ui.diag_note")),
                )
                .child(
                    div().pt(px(8.)).flex().flex_row().child(
                        div()
                            .id("copy-diagnostics")
                            .h(px(32.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(8.))
                            .bg(theme::color(theme::SURFACE_3))
                            .cursor_pointer()
                            .text_size(px(13.))
                            .text_color(theme::color(theme::TEXT))
                            .hover(|s| s.bg(theme::color(theme::BORDER_STRONG)))
                            .on_click(cx.listener(|this, _, _, cx| this.copy_diagnostics(cx)))
                            .child(icon("bug", 14., theme::color(theme::TEXT_3)))
                            .child(self.tr("ui.diag_copy")),
                    ),
                ),
        ]
    }

    /// One row of colour dots, `colors` plus the preset's accent; `set` stores the picked colour.
    fn color_row(
        &self,
        id: &'static str,
        label: &str,
        palette: Vec<Rgb>,
        current: Rgb,
        cx: &mut Context<Self>,
        set: fn(&mut Preset, Rgb),
    ) -> Div {
        let dots = palette.into_iter().enumerate().map(|(ix, c)| {
            let on = c == current;
            div()
                .id((id, ix))
                .size(px(26.))
                .p(px(2.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(if on {
                    theme::color(theme::TEXT)
                } else {
                    gpui_kit::transparent_black()
                })
                .cursor_pointer()
                .on_click(
                    cx.listener(move |this, _, _, cx| this.edit_preset(true, cx, |p| set(p, c))),
                )
                .child(
                    div()
                        .size(px(18.))
                        .rounded_full()
                        .bg(theme::rgb_to_hsla(c))
                        // Black and white dots vanish into the card without a hairline.
                        .border_1()
                        .border_color(theme::color(theme::BORDER_STRONG)),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .py(px(6.))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme::color(theme::TEXT))
                    .child(label.to_string()),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(2.))
                    .children(dots),
            )
    }

    fn cursors_card(&self, p: &Preset, images: &[Arc<Image>], cx: &mut Context<Self>) -> Div {
        let spec = &p.look.cursor;
        let style = self.choice_row(
            "cursor-style",
            &self.tr("choice.cursor_style"),
            CursorChoice::of(spec),
            &[
                (CursorChoice::Keep, "opt.cursor_keep"),
                (CursorChoice::Windows, "opt.cursor_windows"),
                (
                    CursorChoice::Style(CursorStyle::Classic),
                    "opt.cursor_classic",
                ),
                (
                    CursorChoice::Style(CursorStyle::Rounded),
                    "opt.cursor_rounded",
                ),
                (CursorChoice::Style(CursorStyle::Pixel), "opt.cursor_pixel"),
            ],
            cx,
            set_cursor_choice,
        );
        let mut card = card(&self.tr("card.cursors")).child(style);
        match spec {
            CursorSpec::Keep => card = card.child(self.note("cursor.note_keep")),
            CursorSpec::WindowsDefault => card = card.child(self.note("cursor.note_windows")),
            CursorSpec::Generated {
                fill,
                outline,
                accent,
                ..
            } => {
                card = card
                    .child(self.color_row(
                        "cursor-fill",
                        &self.tr("cursor.fill"),
                        palette(&CURSOR_COLORS, *accent),
                        *fill,
                        cx,
                        |p, c| {
                            if let CursorSpec::Generated { fill, .. } = &mut p.look.cursor {
                                *fill = c;
                            }
                        },
                    ))
                    .child(self.color_row(
                        "cursor-outline",
                        &self.tr("cursor.outline"),
                        palette(&CURSOR_COLORS, *accent),
                        *outline,
                        cx,
                        |p, c| {
                            if let CursorSpec::Generated { outline, .. } = &mut p.look.cursor {
                                *outline = c;
                            }
                        },
                    ))
                    .child(
                        div()
                            .mt(px(8.))
                            .px(px(12.))
                            .py(px(10.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .rounded(px(10.))
                            .bg(theme::color(theme::STAGE))
                            .children(images.iter().map(|image| {
                                img(ImageSource::Image(image.clone()))
                                    .size(px(48.))
                                    .flex_none()
                            })),
                    );
            }
        }
        card
    }

    /// "Switch light/dark by time": the agent applies one preset by day and another by night.
    fn schedule_card(&self, accent: Hsla, cx: &mut Context<Self>) -> Div {
        let schedule = self.schedule();
        let mut card = card(&self.tr("card.schedule"))
            .child(self.settings_switch(
                "schedule-on",
                self.tr("sw.schedule"),
                schedule.enabled,
                accent,
                cx,
                |this, v, cx| this.edit_schedule(cx, |s| s.enabled = v),
            ))
            .child(hairline());
        for (slot, label, field_id) in [
            (Slot::Light, "ui.schedule.light", "schedule-light"),
            (Slot::Dark, "ui.schedule.dark", "schedule-dark"),
        ] {
            let current = schedule.preset_for(slot);
            let name = self
                .presets
                .iter()
                .find(|p| p.id == current)
                .map_or_else(|| self.tr("ui.schedule.choose"), |p| p.name.clone());
            let open = self.schedule_pick == Some(slot);
            let input = match slot {
                Slot::Light => &self.schedule_light_at,
                Slot::Dark => &self.schedule_dark_at,
            };
            let picker = div()
                .id(field_id)
                .flex_1()
                .min_w_0()
                .h(px(36.))
                .px(px(12.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .rounded(px(10.))
                .bg(theme::color(theme::SURFACE_3))
                .cursor_pointer()
                .hover(|s| s.opacity(0.85))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_schedule_pick(slot, cx)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(theme::color(theme::TEXT))
                        .child(name),
                )
                .child(icon(
                    if open { "x" } else { "chevron-down" },
                    14.,
                    theme::color(theme::TEXT_3),
                ));
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .py(px(6.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme::color(theme::TEXT))
                            .child(self.tr(label)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(picker)
                            .child(div().w(px(84.)).child(Input::new(input))),
                    )
                    .when(open, |d| {
                        d.child(self.preset_list(slot, current, accent, cx))
                    }),
            );
        }
        card.child(div().pt(px(8.)).child(self.note("ui.schedule.note")))
    }

    /// The unfolded presets of one schedule slot: built-in, then imported.
    fn preset_list(&self, slot: Slot, current: &str, accent: Hsla, cx: &mut Context<Self>) -> Div {
        let tag = match slot {
            Slot::Light => "light",
            Slot::Dark => "dark",
        };
        div()
            .flex()
            .flex_col()
            .p(px(4.))
            .rounded(px(10.))
            .bg(theme::color(theme::SURFACE_3))
            .children(self.presets.iter().enumerate().map(|(i, p)| {
                let id = p.id.clone();
                let chosen = p.id == current;
                div()
                    .id((tag, i))
                    .h(px(32.))
                    .px(px(8.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::color(theme::BORDER_STRONG)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_schedule_preset(slot, id.clone(), cx)
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(theme::color(theme::TEXT))
                            .child(p.name.clone()),
                    )
                    .when(chosen, |d| d.child(icon("check", 14., accent)))
            }))
    }

    /// "Apps to skip": the programs whose windows the agent never restyles.
    fn exclude_card(&self, _accent: Hsla, cx: &mut Context<Self>) -> Div {
        let mut card = card(&self.tr("card.exclude"));
        if self.settings.window_exclude.is_empty() {
            card = card.child(
                div()
                    .py(px(6.))
                    .text_size(px(13.))
                    .text_color(theme::color(theme::TEXT_3))
                    .child(self.tr("ui.exclude.empty")),
            );
        }
        for (i, name) in self.settings.window_exclude.iter().enumerate() {
            let remove = name.clone();
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .min_h(px(34.))
                    .child(icon("monitor", 14., theme::color(theme::TEXT_3)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(theme::color(theme::TEXT))
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .id(("exclude-remove", i))
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::color(theme::SURFACE_3)))
                            .tooltip(tip(self.tr("ui.exclude.remove")))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_exclude(remove.clone(), cx)
                            }))
                            .child(icon("x", 14., theme::color(theme::TEXT_2))),
                    ),
            );
        }
        card.child(
            div()
                .pt(px(8.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&self.exclude_input)),
                )
                .child(
                    div()
                        .id("exclude-add")
                        .h(px(32.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .rounded(px(8.))
                        .bg(theme::color(theme::SURFACE_3))
                        .cursor_pointer()
                        .text_size(px(13.))
                        .text_color(theme::color(theme::TEXT))
                        .hover(|s| s.bg(theme::color(theme::BORDER_STRONG)))
                        .on_click(cx.listener(|this, _, window, cx| this.add_exclude(window, cx)))
                        .child(self.tr("ui.exclude.add")),
                ),
        )
        .child(div().pt(px(8.)).child(self.note("ui.exclude.note")))
    }

    fn keep_card(&self, accent: Hsla, cx: &mut Context<Self>) -> Div {
        let mut card = card(&self.tr("card.keep"));
        for (i, (cat, id, key)) in [
            (LockCategory::Wallpaper, "keep-wallpaper", "lock.wallpaper"),
            (LockCategory::Colors, "keep-colors", "lock.colors"),
            (LockCategory::Taskbar, "keep-taskbar", "lock.taskbar"),
            (LockCategory::Effects, "keep-effects", "lock.effects"),
            (LockCategory::Cursors, "keep-cursors", "lock.cursors"),
            (LockCategory::Windows, "keep-windows", "lock.windows"),
        ]
        .into_iter()
        .enumerate()
        {
            if i > 0 {
                card = card.child(hairline());
            }
            let on = self.settings.locked.contains(&cat);
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .min_h(px(36.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .text_color(theme::color(theme::TEXT))
                            .child(self.tr(key)),
                    )
                    .child(Switch::new(id).checked(on).color(accent).on_change(
                        cx.listener(move |this, v: &bool, _, cx| this.toggle_lock(cat, *v, cx)),
                    )),
            );
        }
        card.child(hairline())
            .child(self.settings_switch(
                "replace-slideshow",
                self.tr("sw.replace_slideshow"),
                self.settings.replace_slideshow,
                accent,
                cx,
                |this, v, cx| this.set_replace_slideshow(v, cx),
            ))
            .child(div().pt(px(8.)).child(self.note("ui.keep_note")))
    }

    fn footer_button(
        &self,
        id: &'static str,
        glyph: &str,
        label: String,
        on_click: ClickHandler,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .flex_1()
            .min_w_0()
            .h(px(36.))
            .px(px(10.))
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .rounded(px(10.))
            .bg(theme::color(theme::SURFACE_2))
            .border_1()
            .border_color(theme::color(theme::SURFACE_2))
            .cursor_pointer()
            .hover(|s| s.bg(theme::color(theme::SURFACE_3)))
            .on_click(on_click)
            .child(icon(glyph, 14., theme::color(theme::TEXT_3)))
            .child(
                div()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(theme::color(theme::TEXT))
                    .child(label),
            )
    }

    pub(super) fn render_inspector(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.effective(self.selected);
        let accent = theme::ui_accent_color(p.look.accent);

        let tabs = [
            (Tab::Look, "ui.tab.look"),
            (Tab::Taskbar, "ui.tab.taskbar"),
            (Tab::System, "ui.tab.system"),
        ]
        .into_iter()
        .map(|(tab, key)| {
            let handler: ClickHandler =
                Box::new(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)));
            Segment {
                label: self.tr(key).into(),
                selected: self.tab == tab,
                on_click: handler,
            }
        })
        .collect();

        let cursor_images = if self.tab == Tab::System {
            self.cursor_images(&p.look.cursor)
        } else {
            Vec::new()
        };
        let body = match self.tab {
            Tab::Look => self.tab_look(&p, accent, cx),
            Tab::Taskbar => self.tab_taskbar(&p, accent, cx),
            Tab::System => self.tab_system(&p, accent, &cursor_images, cx),
        };

        let restore_label = self.tr("ui.restore");
        let restore_color = if self.has_snapshot {
            theme::TEXT
        } else {
            theme::TEXT_3
        };
        let mut restore = self.footer_button(
            "restore",
            "rotate-ccw",
            restore_label,
            Box::new(cx.listener(|this, _, _, cx| this.ask_restore(cx))),
        );
        restore = restore.text_color(theme::color(restore_color));
        if !self.has_snapshot {
            restore = restore.tooltip(tip(self.tr("ui.restore_tip")));
        }
        let windows = self.footer_button(
            "windows-default",
            "monitor",
            self.tr("ui.windows_default"),
            Box::new(cx.listener(|this, _, _, cx| this.ask_reset(cx))),
        );

        div()
            .w(px(INSPECTOR_W))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(theme::color(theme::SURFACE))
            .border_l_1()
            .border_color(theme::color(theme::BORDER))
            .child(
                div()
                    .p(px(16.))
                    .pb(px(4.))
                    .child(segmented("tabs", tabs, 36., true)),
            )
            .child(
                div()
                    .id("inspector-body")
                    .track_scroll(&self.inspector_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .children(body),
            )
            .child(
                div()
                    .p(px(16.))
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(theme::color(theme::BORDER))
                    .child(restore)
                    .child(windows),
            )
    }
}
