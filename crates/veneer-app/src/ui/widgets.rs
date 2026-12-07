//! Small building blocks shared by the stage and the inspector.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::theme;

pub type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(size))
        .flex_none()
        .text_color(color)
}

/// Tooltip builder for `.tooltip(...)`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// Small caps-style heading (GPUI has no letter-spacing, so it is only upper-cased).
pub fn overline(text: &str) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::color(theme::TEXT_3))
        .child(text.to_uppercase())
}

/// Group surface of the inspector.
pub fn card(title: &str) -> Div {
    div()
        .w_full()
        .p(px(16.))
        .rounded(px(12.))
        .bg(theme::color(theme::SURFACE_2))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(div().mb(px(8.)).child(overline(title)))
}

pub fn hairline() -> Div {
    div().w_full().h(px(1.)).bg(theme::color(theme::BORDER))
}

/// One option of a segmented control.
pub struct Segment {
    pub label: SharedString,
    pub selected: bool,
    pub on_click: ClickHandler,
}

/// Pill-shaped segmented control; the selected segment is a raised neutral surface, never the
/// accent. `fill` stretches the segments to the available width.
pub fn segmented(id: &'static str, segments: Vec<Segment>, height: f32, fill: bool) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.))
        .p(px(2.))
        .rounded_full()
        .bg(theme::color(theme::SURFACE_2))
        .border_1()
        .border_color(theme::color(theme::BORDER))
        .children(segments.into_iter().enumerate().map(|(i, seg)| {
            div()
                .id((id, i))
                .when(fill, |d| d.flex_1())
                .h(px(height - 6.))
                .px(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .when(seg.selected, |d| {
                    d.bg(theme::color(theme::SURFACE_3))
                        .text_color(theme::color(theme::TEXT))
                })
                .when(!seg.selected, |d| {
                    d.text_color(theme::color(theme::TEXT_3))
                        .hover(|s| s.text_color(theme::color(theme::TEXT_2)))
                })
                .on_click(seg.on_click)
                .child(seg.label)
        }))
}
