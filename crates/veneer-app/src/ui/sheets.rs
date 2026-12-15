//! Dialogs and sheets added on top of the window: confirmation, "what will change", the first
//! run page and the crash note.

use gpui_kit::prelude::*;
use gpui_kit::*;
use veneer_core::{PlannedChange, SettingKey};

use super::widgets::{ClickHandler, icon};
use crate::app::{Confirm, VeneerApp};
use crate::i18n::{has, tf};
use crate::theme;

/// Locale key naming a setting in the "what will change" list.
pub fn key_label(key: SettingKey) -> Option<&'static str> {
    Some(match key {
        SettingKey::AppsLight => "change.apps_mode",
        SettingKey::SystemLight => "change.system_mode",
        SettingKey::EnableTransparency => "report.transparency",
        SettingKey::ColorPrevalenceTaskbar => "sw.acc_taskbar",
        SettingKey::ColorPrevalenceTitleBars => "sw.acc_title",
        SettingKey::DwmAccentColor => "report.accent_color",
        SettingKey::TaskbarAl => "report.taskbar_align",
        SettingKey::ShowTaskView => "report.task_view",
        SettingKey::TaskbarDa => "report.widgets",
        SettingKey::SearchMode => "report.search",
        SettingKey::TaskbarAutohide => "report.auto_hide",
        SettingKey::ClientAreaAnimation => "report.animations",
        _ => return None,
    })
}

/// Colour tokens (`#RRGGBB`) are shown as they are; the other tokens come from the locale.
fn is_color(token: &str) -> bool {
    token.starts_with('#')
}

impl VeneerApp {
    fn change_name(&self, c: &PlannedChange) -> String {
        match c.key.and_then(key_label) {
            Some(k) => self.tr(k),
            None => self.tr(c.kind.key()),
        }
    }

    fn change_value(&self, token: &str) -> String {
        let key = format!("value.{token}");
        if has(self.lang, &key) {
            self.tr(&key)
        } else {
            token.to_string()
        }
    }

    fn change_value_el(&self, token: &str, color: u32) -> Div {
        let row = div().flex().flex_row().items_center().gap(px(6.));
        let row = if is_color(token) {
            let hex = u32::from_str_radix(&token[1..], 16).unwrap_or(0);
            row.child(
                div()
                    .size(px(12.))
                    .rounded_full()
                    .bg(theme::color(hex))
                    .border_1()
                    .border_color(theme::color(theme::BORDER_STRONG)),
            )
        } else {
            row
        };
        row.child(
            div()
                .text_size(px(12.))
                .text_color(theme::color(color))
                .child(self.change_value(token)),
        )
    }

    /// The small confirmation dialog of Restore and Reset: title, a sentence, Cancel and a
    /// confirm button (red when `danger`).
    pub(super) fn confirm_dialog(
        &self,
        glyph: &str,
        title: String,
        body: String,
        confirm_label: String,
        danger: bool,
        on_cancel: ClickHandler,
        on_confirm: ClickHandler,
    ) -> Div {
        let accent = if danger {
            theme::color(theme::DANGER)
        } else {
            self.accent_now()
        };
        let mut go = self.dialog_button("confirm-go", confirm_label, Some(accent), on_confirm);
        if danger {
            go = go.text_color(theme::color(theme::BG));
        }
        self.dialog_frame(
            glyph,
            if danger {
                theme::color(theme::DANGER)
            } else {
                theme::color(theme::TEXT_2)
            },
            title,
            vec![self.dialog_text(body, theme::TEXT_2)],
            vec![
                self.dialog_button("confirm-cancel", self.tr("ui.pack.cancel"), None, on_cancel),
                go,
            ],
        )
    }

    /// Restore or Reset waiting for a "yes".
    pub(super) fn confirm_sheet(&self, cx: &mut Context<Self>) -> Option<Div> {
        let which = self.confirm?;
        let (glyph, title, body, label, danger) = match which {
            Confirm::Restore => (
                "rotate-ccw",
                "ui.confirm.restore_title",
                "ui.confirm.restore_body",
                "ui.confirm.restore_go",
                false,
            ),
            Confirm::Reset => (
                "monitor",
                "ui.confirm.reset_title",
                "ui.confirm.reset_body",
                "ui.confirm.reset_go",
                true,
            ),
        };
        Some(self.confirm_dialog(
            glyph,
            self.tr(title),
            self.tr(body),
            self.tr(label),
            danger,
            Box::new(cx.listener(|this, _, _, cx| this.cancel_confirm(cx))),
            Box::new(cx.listener(|this, _, _, cx| this.confirm_now(cx))),
        ))
    }

    /// "Will change N items": one row per change, `from -> to`.
    pub(super) fn changes_sheet(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.changes_open {
            return None;
        }
        let items = self.planned.as_deref().unwrap_or(&[]);
        let rows = items.iter().map(|c| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .py(px(7.))
                .border_b_1()
                .border_color(theme::color(theme::BORDER))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(theme::color(theme::TEXT))
                        .child(self.change_name(c)),
                )
                .child(self.change_value_el(&c.from, theme::TEXT_3))
                .child(icon("arrow-right", 12., theme::color(theme::TEXT_3)))
                .child(self.change_value_el(&c.to, theme::TEXT))
        });
        let list = div()
            .id("changes-list")
            .max_h(px(340.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(rows)
            .into_any_element();
        Some(self.dialog_frame(
            "list-checks",
            theme::color(theme::TEXT_2),
            tf(
                self.lang,
                "ui.changes.title",
                &[("n", &items.len().to_string())],
            ),
            vec![
                self.dialog_text(self.tr("ui.changes.note"), theme::TEXT_2),
                list,
            ],
            vec![self.dialog_button(
                "changes-close",
                self.tr("ui.changes.close"),
                Some(self.accent_now()),
                Box::new(cx.listener(|this, _, _, cx| this.dismiss(cx))),
            )],
        ))
    }

    /// The one-page welcome of the first run.
    pub(super) fn welcome_sheet(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.welcome || self.crash.is_some() {
            return None;
        }
        let point = |glyph: &str, key: &str| {
            div()
                .flex()
                .flex_row()
                .gap(px(12.))
                .child(icon(glyph, 16., theme::color(theme::TEXT_2)).mt(px(1.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .text_color(theme::color(theme::TEXT_2))
                        .child(self.tr(key)),
                )
                .into_any_element()
        };
        Some(self.dialog_frame(
            "sparkles",
            self.accent_now(),
            self.tr("ui.welcome.title"),
            vec![
                point("palette", "ui.welcome.changes"),
                point("rotate-ccw", "ui.welcome.restore"),
                point("layers", "ui.welcome.agent"),
            ],
            vec![self.dialog_button(
                "welcome-go",
                self.tr("ui.welcome.go"),
                Some(self.accent_now()),
                Box::new(cx.listener(|this, _, _, cx| this.finish_welcome(cx))),
            )],
        ))
    }

    /// "Veneer crashed last time": copy diagnostics, or close.
    pub(super) fn crash_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let text = self.crash.as_ref()?;
        let headline = crate::crash::headline(text);
        let mut body = vec![self.dialog_text(self.tr("ui.crash.body"), theme::TEXT_2)];
        if !headline.is_empty() {
            body.push(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(theme::color(theme::STAGE))
                    .text_size(px(12.))
                    .text_color(theme::color(theme::TEXT_3))
                    .child(headline)
                    .into_any_element(),
            );
        }
        Some(self.dialog_frame(
            "triangle-alert",
            theme::color(theme::DANGER),
            self.tr("ui.crash.title"),
            body,
            vec![
                self.dialog_button(
                    "crash-copy",
                    self.tr("ui.crash.copy"),
                    None,
                    Box::new(cx.listener(|this, _, _, cx| this.copy_diagnostics(cx))),
                ),
                self.dialog_button(
                    "crash-close",
                    self.tr("ui.crash.close"),
                    Some(self.accent_now()),
                    Box::new(cx.listener(|this, _, _, cx| this.close_crash(cx))),
                ),
            ],
        ))
    }
}
