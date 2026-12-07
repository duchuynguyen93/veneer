//! Window chrome, stage (big mock screen + Apply), preset strip and the report sheet.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::TitleBar;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::prelude::*;
use gpui_kit::*;
use veneer_core::{Outcome, Preset, Rgb};

use super::inspector::INSPECTOR_W;
use super::mock_screen;
use super::widgets::{ClickHandler, Segment, icon, overline, segmented, tip};
use crate::app::VeneerApp;
use crate::i18n::{Lang, tf};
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
        div()
            .id("apply")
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
    }

    fn preset_card(&self, ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let preset = self.effective(ix);
        let ring = theme::ui_accent_color(preset.look.accent);
        let selected = ix == self.selected;
        let thumb = mock_screen(
            &preset,
            self.previews.get(&preset.id).cloned(),
            THUMB_W - 8.,
            false,
            8.,
        )
        .rounded(px(8.));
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
                    .child(thumb),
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
        let below =
            banner_h + 20.0 + 56.0 + 24.0 + 16.0 + 6.0 + (THUMB_W - 8.0) * 9.0 / 16.0 + 40.0 + 12.0;
        let max_h = f32::from(vp.height) - TITLE_BAR_H - STAGE_PAD * 2.0 - below;
        let screen_w = (stage_w - STAGE_PAD * 2.0)
            .min(max_h * 16.0 / 9.0)
            .max(320.0);
        let screen = mock_screen(
            &preset,
            self.previews.get(&preset.id).cloned(),
            screen_w,
            true,
            14.,
        )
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
        let cards: Vec<_> = (0..self.presets.len())
            .map(|ix| self.preset_card(ix, cx).into_any_element())
            .collect();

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
                            .child(self.apply_button(preset.look.accent, cx)),
                    )
                    .child(
                        div()
                            .mt(px(24.))
                            .mb(px(12.))
                            .child(overline(&self.tr("ui.presets"))),
                    )
                    .child(
                        div()
                            .id("strip")
                            .w_full()
                            .flex()
                            .flex_row()
                            .gap(px(12.))
                            .overflow_x_scroll()
                            .pb(px(6.))
                            .children(cards),
                    ),
            )
            .children(self.report_sheet(cx))
    }
}

impl VeneerApp {
    fn dialog_button(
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
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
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
            .children(self.lost_dialog(cx))
            .children(self.toast_pill())
    }
}
