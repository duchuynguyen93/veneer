//! Window chrome, stage (big mock screen + Apply), preset strip and the report sheet.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::TitleBar;
use gpui_kit::component::input::Input;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::prelude::*;
use gpui_kit::*;
use veneer_core::{Outcome, Preset, Rgb};

use super::inspector::INSPECTOR_W;
use super::mock_screen;
use super::widgets::{ClickHandler, Segment, icon, overline, segmented, tip};
use crate::app::VeneerApp;
use crate::i18n::{Lang, tf};
use crate::keys;
use crate::theme;

pub const TITLE_BAR_H: f32 = 44.0;
const STAGE_PAD: f32 = 24.0;
const THUMB_W: f32 = 176.0;

impl VeneerApp {
    fn lang_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let seg = |lang: Lang, label: &'static str, cx: &mut Context<Self>| {
            let handler: ClickHandler =
                Box::new(cx.listener(move |this, _, _, cx| this.set_lang(lang, cx)));
            Segment {
                label: label.into(),
                selected: self.lang == lang,
                on_click: handler,
            }
        };
        div()
            .id("lang-switch")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .pl(px(10.))
            .h(px(28.))
            .rounded_full()
            .bg(theme::color(theme::SURFACE_2))
            .border_1()
            .border_color(theme::color(theme::BORDER))
            .tooltip(tip(self.tr("ui.lang_tip")))
            .child(icon("languages", 14., theme::color(theme::TEXT_3)))
            .child(
                segmented(
                    "lang",
                    vec![seg(Lang::Vi, "VI", cx), seg(Lang::En, "EN", cx)],
                    28.,
                    false,
                )
                .border_0()
                .bg(gpui_kit::transparent_black())
                .px(px(0.)),
            )
    }

    fn title_bar(&self, accent: Hsla, cx: &mut Context<Self>) -> impl IntoElement {
        TitleBar::new()
            .h(px(TITLE_BAR_H))
            .bg(theme::color(theme::BG))
            .border_color(theme::color(theme::BORDER))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(div().ml(px(12.)).size(px(10.)).rounded(px(2.)).bg(accent))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::color(theme::TEXT))
                            .child("Veneer"),
                    ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("diagnostics")
                    .mr(px(8.))
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::color(theme::SURFACE_2)))
                    .tooltip(tip(self.tr("ui.diag_tip")))
                    .on_click(cx.listener(|this, _, _, cx| this.copy_diagnostics(cx)))
                    .child(icon("bug", 15., theme::color(theme::TEXT_3))),
            )
            .child(div().mr(px(8.)).child(self.lang_switch(cx)))
    }

    fn apply_button(&self, accent: Rgb, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = theme::ui_accent(accent);
        let fg = theme::on_color(bg);
        let blocked = self.blocked_banner().is_some();
        let busy = self.busy.is_some();
        let label = match (self.busy, self.applied_flash) {
            (Some(key), _) => self.tr(key),
            (None, true) => self.tr("ui.applied_short"),
            (None, false) => self.tr("ui.apply"),
        };
        let glyph: AnyElement = if busy {
            Spinner::new().small().color(fg).into_any_element()
        } else if self.applied_flash {
            icon("check", 16., fg).into_any_element()
        } else {
            icon("sparkles", 16., fg).into_any_element()
        };
        let differs = self.applied_differs();
        div()
            .id("apply")
            .relative()
            .h(px(44.))
            .px(px(28.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .rounded(px(10.))
            .bg(theme::rgb_to_hsla(bg))
            .text_color(fg)
            .when(!busy && !blocked, |d| {
                d.cursor_pointer()
                    .hover(|s| s.opacity(0.92))
                    .on_click(cx.listener(|this, _, _, cx| this.apply(cx)))
            })
            .when(busy || blocked, |d| d.opacity(0.7))
            .child(glyph)
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label),
            )
            // "Not applied yet": the selected preset (with its tweaks) is not what is in use.
            .when(differs && !busy && !self.applied_flash, |d| {
                d.child(
                    div()
                        .id("apply-dot")
                        .absolute()
                        .top(px(-4.))
                        .right(px(-4.))
                        .size(px(14.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(theme::color(theme::STAGE))
                        .tooltip(tip(self.tr("ui.not_applied_tip")))
                        .child(div().size(px(8.)).rounded_full().bg(theme::color(0xFFB020))),
                )
            })
    }

    /// "Will change N items" next to Apply; opens the list.
    fn changes_link(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let planned = self.planned.as_ref()?;
        let base = div()
            .id("changes-link")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.));
        if planned.is_empty() {
            return Some(
                base.child(icon("check", 13., theme::color(theme::TEXT_3)))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme::color(theme::TEXT_3))
                            .child(self.tr("ui.changes.none")),
                    ),
            );
        }
        let accent = self.accent_now();
        Some(
            base.cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.open_changes(cx)))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(accent)
                        .hover(|s| s.opacity(0.8))
                        .child(tf(
                            self.lang,
                            "ui.changes.link",
                            &[("n", &planned.len().to_string())],
                        )),
                )
                .child(icon("chevron-right", 13., accent)),
        )
    }

    fn preset_card(&self, ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let preset = self.effective(ix);
        let ring = theme::ui_accent_color(preset.look.accent);
        let selected = ix == self.selected;
        let imported = self.is_imported(ix);
        let thumb =
            mock_screen(&preset, self.preview_of(&preset), THUMB_W - 8., false, 8.).rounded(px(8.));
        div()
            .id(("card", ix))
            .group(format!("card-{ix}"))
            .w(px(THUMB_W))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.select(ix, window, cx)))
            .child(
                div()
                    .p(px(3.))
                    .rounded(px(11.))
                    .border_2()
                    .border_color(if selected {
                        ring
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .group_hover(format!("card-{ix}"), |s| {
                        if selected {
                            s
                        } else {
                            s.border_color(theme::color(theme::BORDER_STRONG))
                        }
                    })
                    .relative()
                    .child(thumb)
                    .when(self.is_applied(&preset.id), |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(10.))
                                .left(px(10.))
                                .h(px(18.))
                                .px(px(7.))
                                .flex()
                                .items_center()
                                .rounded_full()
                                .bg(ring)
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::on_color(preset.look.accent))
                                .child(self.tr("ui.in_use")),
                        )
                    })
                    .when(imported, |d| {
                        d.child(
                            div()
                                .id(("delete-theme", ix))
                                .absolute()
                                .top(px(10.))
                                .right(px(10.))
                                .size(px(24.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(theme::color(theme::BG).opacity(0.78))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::color(theme::DANGER).opacity(0.9)))
                                .tooltip(tip(self.tr("ui.pack.delete_tip")))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.ask_delete(ix, cx);
                                }))
                                .child(icon("trash-2", 13., theme::color(theme::TEXT))),
                        )
                    }),
            )
            .child(
                div()
                    .px(px(4.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::color(if selected {
                        theme::TEXT
                    } else {
                        theme::TEXT_2
                    }))
                    .child(preset.name.clone()),
            )
    }

    /// Small text button on the right of the presets header.
    fn rail_button(
        &self,
        id: &'static str,
        glyph: &str,
        label: String,
        on_click: ClickHandler,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(28.))
            .px(px(10.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::color(theme::SURFACE_2)))
            .on_click(on_click)
            .child(icon(glyph, 14., theme::color(theme::TEXT_3)))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::color(theme::TEXT_2))
                    .child(label),
            )
    }

    fn report_sheet(&self, cx: &mut Context<Self>) -> Option<Div> {
        let report = self.report.as_ref()?;
        let (ok, skipped, failed) = report.counts();
        let title = match &report.title_name {
            Some(n) => tf(self.lang, report.title_key, &[("name", n)]),
            None => self.tr(report.title_key),
        };
        let summary = tf(
            self.lang,
            "ui.sheet.summary",
            &[
                ("ok", &ok.to_string()),
                ("skipped", &skipped.to_string()),
                ("failed", &failed.to_string()),
            ],
        );
        let rows = report.items.iter().map(|item| {
            let why = |r: &veneer_core::Reason| match &r.detail {
                Some(d) => format!("{}: {d}", self.tr(r.key)),
                None => self.tr(r.key),
            };
            let (glyph, color, note) = match &item.outcome {
                Outcome::Ok => ("check", theme::OK, None),
                Outcome::Skipped(r) => ("minus", theme::TEXT_3, Some(why(r))),
                Outcome::Failed(r) => ("x", theme::DANGER, Some(why(r))),
            };
            div()
                .flex()
                .flex_row()
                .gap(px(10.))
                .child(icon(glyph, 14., theme::color(color)).mt(px(2.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(theme::color(theme::TEXT))
                                .child(self.tr(item.item.key())),
                        )
                        .children(note.map(|n| {
                            div()
                                .text_size(px(12.))
                                .text_color(theme::color(theme::TEXT_3))
                                .child(n)
                        })),
                )
        });
        Some(
            div()
                .absolute()
                .bottom_0()
                .left(px(STAGE_PAD))
                .right(px(STAGE_PAD))
                .max_h(px(330.))
                .flex()
                .flex_col()
                .rounded_t(px(14.))
                .bg(theme::color(theme::SURFACE_2))
                .border_1()
                .border_b_0()
                .border_color(theme::color(theme::BORDER_STRONG))
                .shadow(vec![BoxShadow {
                    color: theme::color(0x000000).opacity(0.5),
                    offset: point(px(0.), px(-8.)),
                    blur_radius: px(32.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .child(
                    div()
                        .px(px(16.))
                        .py(px(12.))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::color(theme::TEXT))
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(theme::color(theme::TEXT_2))
                                        .child(summary),
                                ),
                        )
                        .when(report.undoable && self.can_undo(), |d| {
                            d.child(
                                div()
                                    .id("undo-apply")
                                    .h(px(30.))
                                    .px(px(12.))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .rounded(px(8.))
                                    .bg(theme::color(theme::SURFACE_3))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::color(theme::BORDER_STRONG)))
                                    .on_click(cx.listener(|this, _, _, cx| this.undo(cx)))
                                    .child(icon("undo-2", 13., theme::color(theme::TEXT)))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(theme::color(theme::TEXT))
                                            .child(self.tr("ui.undo")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(theme::color(theme::TEXT_3))
                                            .child("Ctrl+Z"),
                                    ),
                            )
                        })
                        .when(report.needs_restart, |d| {
                            d.child(
                                div()
                                    .id("restart-explorer")
                                    .h(px(30.))
                                    .px(px(12.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(8.))
                                    .bg(theme::color(theme::SURFACE_3))
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .text_color(theme::color(theme::TEXT))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.restart_explorer(cx)),
                                    )
                                    .child(self.tr("ui.restart_explorer")),
                            )
                        })
                        .child(
                            div()
                                .id("close-report")
                                .size(px(28.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::color(theme::SURFACE_3)))
                                .on_click(cx.listener(|this, _, _, cx| this.close_report(cx)))
                                .child(icon("x", 14., theme::color(theme::TEXT_2))),
                        ),
                )
                .child(
                    div()
                        .id("report-rows")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(16.))
                        .pb(px(16.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .children(rows),
                ),
        )
    }

    fn render_stage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let preset: Preset = self.effective(self.selected);
        let vp = window.viewport_size();
        let stage_w = f32::from(vp.width) - INSPECTOR_W;
        // The screen takes the width of the stage, but never so much height that the name row
        // and the preset strip below it fall off the window.
        let banner = self.blocked_banner();
        let banner_h = if banner.is_some() { 52.0 } else { 0.0 };
        let has_imported = self.presets.len() > self.builtin_len;
        // Group labels over the two groups of cards, only while there is an imported group.
        let group_h = if has_imported { 22.0 } else { 0.0 };
        let below = banner_h
            + group_h
            + 20.0
            + 56.0
            + 24.0
            + 24.0
            + 6.0
            + (THUMB_W - 8.0) * 9.0 / 16.0
            + 40.0
            + 12.0;
        let max_h = f32::from(vp.height) - TITLE_BAR_H - STAGE_PAD * 2.0 - below;
        let screen_w = (stage_w - STAGE_PAD * 2.0)
            .min(max_h * 16.0 / 9.0)
            .max(320.0);
        let screen = mock_screen(&preset, self.preview_of(&preset), screen_w, true, 14.)
            .rounded(px(14.))
            .border_1()
            .border_color(theme::color(theme::BORDER_STRONG))
            .shadow(vec![BoxShadow {
                color: theme::color(0x000000).opacity(0.55),
                offset: point(px(0.), px(24.)),
                blur_radius: px(48.),
                spread_radius: px(0.),
                inset: false,
            }]);
        let builtin_cards: Vec<_> = (0..self.builtin_len)
            .map(|ix| self.preset_card(ix, cx).into_any_element())
            .collect();
        let imported_cards: Vec<_> = (self.builtin_len..self.presets.len())
            .map(|ix| self.preset_card(ix, cx).into_any_element())
            .collect();
        let group = |label: String, cards: Vec<AnyElement>| {
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(overline(&label))
                .child(div().flex().flex_row().gap(px(12.)).children(cards))
        };
        let strip: Vec<AnyElement> = if has_imported {
            vec![
                group(self.tr("ui.pack.builtin"), builtin_cards).into_any_element(),
                group(self.tr("ui.pack.imported"), imported_cards)
                    .pl(px(16.))
                    .border_l_1()
                    .border_color(theme::color(theme::BORDER))
                    .into_any_element(),
            ]
        } else {
            builtin_cards
        };

        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(theme::color(theme::STAGE))
            .child(
                div()
                    .size_full()
                    .p(px(STAGE_PAD))
                    .flex()
                    .flex_col()
                    .children(banner.map(|key| {
                        div()
                            .mb(px(12.))
                            .h(px(40.))
                            .px(px(14.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .rounded(px(10.))
                            .bg(theme::color(theme::SURFACE_2))
                            .border_1()
                            .border_color(theme::color(theme::DANGER).opacity(0.6))
                            .child(icon("triangle-alert", 16., theme::color(theme::DANGER)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(theme::color(theme::TEXT))
                                    .child(self.tr(key)),
                            )
                    }))
                    .child(div().flex().flex_row().child(screen))
                    .child(
                        div()
                            .mt(px(20.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(24.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(28.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::color(theme::TEXT))
                                            .child(preset.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(14.))
                                            .text_color(theme::color(theme::TEXT_2))
                                            .child(self.tagline(&preset)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(18.))
                                    .children(self.changes_link(cx))
                                    .child(self.apply_button(preset.look.accent, cx)),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(24.))
                            .mb(px(8.))
                            .h(px(28.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(overline(&self.tr("ui.presets")))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(4.))
                                    .child(self.rail_button(
                                        "import-theme",
                                        "download",
                                        self.tr("ui.pack.import"),
                                        Box::new(cx.listener(|this, _, _, cx| {
                                            this.choose_import_file(cx)
                                        })),
                                    ))
                                    .child(self.rail_button(
                                        "export-theme",
                                        "upload",
                                        self.tr("ui.pack.export"),
                                        Box::new(cx.listener(|this, _, window, cx| {
                                            this.open_export(window, cx)
                                        })),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("strip")
                            .track_scroll(&self.strip_scroll)
                            .w_full()
                            .flex()
                            .flex_row()
                            .gap(px(12.))
                            .overflow_x_scroll()
                            .pb(px(6.))
                            .children(strip),
                    ),
            )
            .children(self.report_sheet(cx))
    }
}

impl VeneerApp {
    pub(super) fn dialog_button(
        &self,
        id: &'static str,
        label: String,
        primary: Option<Hsla>,
        on_click: ClickHandler,
    ) -> Stateful<Div> {
        let b = div()
            .id(id)
            .h(px(36.))
            .px(px(14.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .cursor_pointer()
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .on_click(on_click);
        match primary {
            Some(bg) => b
                .bg(bg)
                .text_color(theme::on_color(theme::ui_accent(
                    self.effective(self.selected).look.accent,
                )))
                .hover(|s| s.opacity(0.92)),
            None => b
                .bg(theme::color(theme::SURFACE_3))
                .text_color(theme::color(theme::TEXT))
                .hover(|s| s.bg(theme::color(theme::BORDER_STRONG))),
        }
        .child(label)
    }

    /// Shown when the record of the original look is gone (see `CoreError::SnapshotLost`).
    fn lost_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.snapshot_lost {
            return None;
        }
        let accent = theme::ui_accent_color(self.effective(self.selected).look.accent);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme::color(0x000000).opacity(0.6))
                .child(
                    div()
                        .w(px(460.))
                        .p(px(24.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .rounded(px(14.))
                        .bg(theme::color(theme::SURFACE_2))
                        .border_1()
                        .border_color(theme::color(theme::BORDER_STRONG))
                        .shadow(vec![BoxShadow {
                            color: theme::color(0x000000).opacity(0.5),
                            offset: point(px(0.), px(16.)),
                            blur_radius: px(48.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(10.))
                                .child(icon("triangle-alert", 18., theme::color(theme::DANGER)))
                                .child(
                                    div()
                                        .text_size(px(16.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::color(theme::TEXT))
                                        .child(self.tr("ui.lost.title")),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(theme::color(theme::TEXT_2))
                                .child(self.tr("ui.lost.body")),
                        )
                        .child(
                            div()
                                .mt(px(8.))
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .child(self.dialog_button(
                                    "lost-reset",
                                    self.tr("ui.lost.reset"),
                                    Some(accent),
                                    Box::new(
                                        cx.listener(|this, _, _, cx| this.reset_from_lost(cx)),
                                    ),
                                ))
                                .child(self.dialog_button(
                                    "lost-force",
                                    self.tr("ui.lost.force"),
                                    None,
                                    Box::new(
                                        cx.listener(|this, _, _, cx| this.apply_with(true, cx)),
                                    ),
                                ))
                                .child(self.dialog_button(
                                    "lost-cancel",
                                    self.tr("ui.lost.cancel"),
                                    None,
                                    Box::new(cx.listener(|this, _, _, cx| this.dismiss_lost(cx))),
                                )),
                        ),
                ),
        )
    }

    /// Frame of the small confirmation dialogs: icon + title, body rows, right-aligned buttons.
    pub(super) fn dialog_frame(
        &self,
        glyph: &str,
        glyph_color: Hsla,
        title: String,
        body: Vec<AnyElement>,
        buttons: Vec<Stateful<Div>>,
    ) -> Div {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::color(0x000000).opacity(0.6))
            .child(
                div()
                    .w(px(460.))
                    .p(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .rounded(px(14.))
                    .bg(theme::color(theme::SURFACE_2))
                    .border_1()
                    .border_color(theme::color(theme::BORDER_STRONG))
                    .shadow(vec![BoxShadow {
                        color: theme::color(0x000000).opacity(0.5),
                        offset: point(px(0.), px(16.)),
                        blur_radius: px(48.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .child(icon(glyph, 18., glyph_color))
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::color(theme::TEXT))
                                    .child(title),
                            ),
                    )
                    .children(body)
                    .child(
                        div()
                            .mt(px(8.))
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap(px(8.))
                            .children(buttons),
                    ),
            )
    }

    pub(super) fn dialog_text(&self, text: String, color: u32) -> AnyElement {
        div()
            .text_size(px(13.))
            .text_color(theme::color(color))
            .child(text)
            .into_any_element()
    }

    pub(super) fn accent_now(&self) -> Hsla {
        theme::ui_accent_color(self.effective(self.selected).look.accent)
    }

    /// "Import theme X by Y?" for a pack that was opened or picked.
    fn import_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.pending_import.as_ref()?;
        let ask = tf(
            self.lang,
            "ui.pack.import_ask",
            &[("name", &p.name), ("author", &p.author)],
        );
        Some(self.dialog_frame(
            "download",
            theme::color(theme::TEXT_2),
            self.tr("ui.pack.import_title"),
            vec![
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::color(theme::TEXT))
                    .child(ask)
                    .into_any_element(),
                self.dialog_text(self.tr("ui.pack.import_note"), theme::TEXT_2),
            ],
            vec![
                self.dialog_button(
                    "import-cancel",
                    self.tr("ui.pack.cancel"),
                    None,
                    Box::new(cx.listener(|this, _, _, cx| this.cancel_import(cx))),
                ),
                self.dialog_button(
                    "import-go",
                    self.tr("ui.pack.import_confirm"),
                    Some(self.accent_now()),
                    Box::new(cx.listener(|this, _, window, cx| this.confirm_import(window, cx))),
                ),
            ],
        ))
    }

    /// A problem or a note with an OK button.
    fn message_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let m = self.message.as_ref()?;
        let (glyph, color) = if m.error {
            ("triangle-alert", theme::color(theme::DANGER))
        } else {
            ("info", theme::color(theme::TEXT_2))
        };
        Some(
            self.dialog_frame(
                glyph,
                color,
                m.title.clone(),
                m.lines
                    .iter()
                    .map(|l| self.dialog_text(l.clone(), theme::TEXT_2))
                    .collect(),
                vec![self.dialog_button(
                    "message-ok",
                    self.tr("ui.message.ok"),
                    Some(self.accent_now()),
                    Box::new(cx.listener(|this, _, _, cx| this.close_message(cx))),
                )],
            ),
        )
    }

    fn delete_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let ix = self.confirm_delete?;
        let name = self.presets.get(ix)?.name.clone();
        Some(self.dialog_frame(
            "trash-2",
            theme::color(theme::DANGER),
            self.tr("ui.pack.delete_title"),
            vec![
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::color(theme::TEXT))
                    .child(tf(self.lang, "ui.pack.delete_ask", &[("name", &name)]))
                    .into_any_element(),
                self.dialog_text(self.tr("ui.pack.delete_body"), theme::TEXT_2),
            ],
            vec![
                self.dialog_button(
                    "delete-cancel",
                    self.tr("ui.pack.cancel"),
                    None,
                    Box::new(cx.listener(|this, _, _, cx| this.cancel_delete(cx))),
                ),
                self.dialog_button(
                    "delete-go",
                    self.tr("ui.pack.delete_confirm"),
                    Some(theme::color(theme::DANGER)),
                    Box::new(
                        cx.listener(|this, _, window, cx| this.confirm_delete_now(window, cx)),
                    ),
                )
                .text_color(theme::color(theme::BG)),
            ],
        ))
    }

    fn export_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let input = self.export_author.as_ref()?;
        let name = self.effective(self.selected).name;
        Some(self.dialog_frame(
            "upload",
            theme::color(theme::TEXT_2),
            self.tr("ui.pack.export_title"),
            vec![
                self.dialog_text(
                    tf(self.lang, "ui.pack.export_body", &[("name", &name)]),
                    theme::TEXT_2,
                ),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(overline(&self.tr("ui.pack.author")))
                    .child(Input::new(input))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::color(theme::TEXT_3))
                            .child(self.tr("ui.pack.author_hint")),
                    )
                    .into_any_element(),
            ],
            vec![
                self.dialog_button(
                    "export-cancel",
                    self.tr("ui.pack.cancel"),
                    None,
                    Box::new(cx.listener(|this, _, _, cx| this.cancel_export(cx))),
                ),
                self.dialog_button(
                    "export-go",
                    self.tr("ui.pack.choose_file"),
                    Some(self.accent_now()),
                    Box::new(cx.listener(|this, _, _, cx| this.confirm_export(cx))),
                ),
            ],
        ))
    }

    /// "Save as new theme": the name field.
    fn save_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let input = self.save_name.as_ref()?;
        let name = self.effective(self.selected).name;
        Some(self.dialog_frame(
            "layers",
            theme::color(theme::TEXT_2),
            self.tr("ui.save.title"),
            vec![
                self.dialog_text(
                    tf(self.lang, "ui.save.body", &[("name", &name)]),
                    theme::TEXT_2,
                ),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(overline(&self.tr("ui.save.name")))
                    .child(Input::new(input))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::color(theme::TEXT_3))
                            .child(self.tr("ui.save.name_hint")),
                    )
                    .into_any_element(),
            ],
            vec![
                self.dialog_button(
                    "save-cancel",
                    self.tr("ui.pack.cancel"),
                    None,
                    Box::new(cx.listener(|this, _, _, cx| this.cancel_save_as(cx))),
                ),
                self.dialog_button(
                    "save-go",
                    self.tr("ui.save.go"),
                    Some(self.accent_now()),
                    Box::new(cx.listener(|this, _, window, cx| this.confirm_save_as(window, cx))),
                ),
            ],
        ))
    }

    fn toast_pill(&self) -> Option<Div> {
        let key = self.toast?;
        Some(
            div()
                .absolute()
                .bottom(px(24.))
                .left_0()
                .w_full()
                .flex()
                .justify_center()
                .child(
                    div()
                        .h(px(36.))
                        .px(px(14.))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .rounded_full()
                        .bg(theme::color(theme::SURFACE_3))
                        .border_1()
                        .border_color(theme::color(theme::BORDER_STRONG))
                        .child(icon("check", 14., theme::color(theme::OK)))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(theme::color(theme::TEXT))
                                .child(self.tr(key)),
                        ),
                ),
        )
    }
}

impl Render for VeneerApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = theme::ui_accent_color(self.effective(self.selected).look.accent);
        // Keys need a focused view under the root. A closed text field takes its focus with it.
        let typing = self.export_author.is_some()
            || self.save_name.is_some()
            || self.inspector_typing(window, cx);
        if !typing && !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .key_context(if typing {
                keys::MODAL_CONTEXT
            } else {
                keys::CONTEXT
            })
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &keys::ApplyNow, _, cx| this.key_apply(cx)))
            .on_action(cx.listener(|this, _: &keys::Dismiss, _, cx| this.dismiss(cx)))
            .on_action(
                cx.listener(|this, _: &keys::PrevPreset, window, cx| this.key_step(-1, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &keys::NextPreset, window, cx| this.key_step(1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &keys::Undo, _, cx| this.key_undo(cx)))
            .on_action(
                cx.listener(|this, _: &keys::TabLook, _, cx| {
                    this.key_tab(crate::app::Tab::Look, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &keys::TabTaskbar, _, cx| {
                this.key_tab(crate::app::Tab::Taskbar, cx)
            }))
            .on_action(cx.listener(|this, _: &keys::TabSystem, _, cx| {
                this.key_tab(crate::app::Tab::System, cx)
            }))
            .font_family(theme::FONT)
            .bg(theme::color(theme::BG))
            .text_color(theme::color(theme::TEXT))
            .child(self.title_bar(accent, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .child(self.render_stage(window, cx))
                    .child(self.render_inspector(cx)),
            )
            .children(self.welcome_sheet(cx))
            .children(self.lost_dialog(cx))
            .children(self.changes_sheet(cx))
            .children(self.confirm_sheet(cx))
            .children(self.crash_dialog(cx))
            .children(self.import_dialog(cx))
            .children(self.delete_dialog(cx))
            .children(self.export_dialog(cx))
            .children(self.save_dialog(cx))
            .children(self.message_dialog(cx))
            .children(self.toast_pill())
    }
}
