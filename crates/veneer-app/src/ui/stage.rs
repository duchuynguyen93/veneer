//! The mock desktop: wallpaper with the bar, a fake window and fake widgets drawn from the
//! preset's look, tweaks and shell. Used large on the stage and small on preset thumbnails.
//!
//! GPUI has no backdrop blur, so `blur` is faked: the translucent surfaces get an extra tint
//! layer whose strength follows the slider.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::*;
use veneer_core::{BarAlign, BarEdge, Preset, TaskbarAlign, ThemeMode, WidgetKind};

use crate::theme;

/// Reference desktop width the pixel values of tweaks and bar are expressed against.
const REFERENCE_W: f32 = 1280.0;

fn shadow(color: Hsla, y: f32, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

/// Surface colours shared by bar, window and widgets.
struct Material {
    bg: Hsla,
    ink: Hsla,
    ink_dim: Hsla,
    accent: Hsla,
    radius: f32,
    shadows: Vec<BoxShadow>,
}

impl Material {
    fn new(p: &Preset, scale: f32, detailed: bool) -> Material {
        let look = &p.look;
        let tw = p.tweaks.clamped();
        let dark = look.system_mode == ThemeMode::Dark;
        let base = if dark {
            theme::color(0x1C1D21)
        } else {
            theme::color(0xF4F5F7)
        };
        let alpha = if look.transparency { tw.opacity } else { 1.0 };
        // Faked blur: pull the translucent surface towards a flatter, denser tint.
        let alpha = if look.transparency {
            alpha + (1.0 - alpha) * tw.blur * 0.35
        } else {
            alpha
        };
        let ink = if dark {
            theme::color(0xFFFFFF)
        } else {
            theme::color(0x23252B)
        };
        let accent = theme::rgb_to_hsla(look.accent);
        let mut shadows = Vec::new();
        if detailed && tw.shadow > 0.0 {
            let k = tw.shadow;
            shadows.push(shadow(
                theme::color(0x000000).opacity(0.45 * k),
                8.0 * scale * 2.0,
                24.0 * scale * 2.0 * k.max(0.3),
                0.0,
            ));
        }
        if tw.glow > 0.05 {
            shadows.push(shadow(
                accent.opacity(0.55 * tw.glow),
                0.0,
                18.0 * scale * 2.0 * tw.glow,
                0.0,
            ));
        }
        Material {
            bg: base.opacity(alpha),
            ink: ink.opacity(0.9),
            ink_dim: ink.opacity(0.45),
            accent,
            radius: tw.corner_radius * scale * 2.0,
            shadows,
        }
    }
}

/// Space the bar takes at each screen edge, in px.
#[derive(Default, Clone, Copy)]
struct Insets {
    top: f32,
    right: f32,
    bottom: f32,
    left: f32,
}

fn bar(p: &Preset, m: &Material, scale: f32) -> (Div, Insets) {
    let spec = p.shell.bar.clamped();
    let look = &p.look;
    let vertical = spec.edge.is_vertical();
    let thick = (spec.thickness * scale).max(8.0);
    let gap = if spec.floating {
        (spec.margin * scale).max(3.0)
    } else {
        0.0
    };
    let icon = (spec.icon_size * scale).clamp(3.0, thick * 0.8);
    let icon_gap = icon * 0.55;
    let radius = m.radius.min(thick * 0.5);
    let radius = if spec.floating {
        radius.max(thick * 0.3)
    } else {
        radius
    };
    let tinted = if look.accent_on_taskbar {
        m.accent.opacity(m.bg.a)
    } else {
        m.bg
    };
    let ink = if look.accent_on_taskbar {
        theme::on_color(look.accent)
    } else {
        m.ink
    };

    let icons = (0..5).map(|i| {
        div()
            .size(px(icon))
            .flex_shrink_0()
            .rounded(px((radius * 0.5).min(icon * 0.3)))
            .bg(if i == 0 && !look.accent_on_taskbar {
                m.accent
            } else {
                ink.opacity(0.5)
            })
    });
    let centered = matches!(look.taskbar_align, TaskbarAlign::Center);

    let mut b = div()
        .flex()
        .items_center()
        .gap(px(icon_gap))
        .overflow_hidden()
        .bg(tinted)
        .shadow(m.shadows.clone());
    b = if vertical {
        b.flex_col()
            .w_full()
            .h(relative(spec.length))
            .py(px(icon_gap))
    } else {
        b.flex_row()
            .h_full()
            .w(relative(spec.length))
            .px(px(icon_gap))
    };
    if centered {
        b = b.justify_center();
    }
    b = if spec.floating {
        b.rounded(px(radius))
    } else {
        match spec.edge {
            BarEdge::Bottom => b.rounded_t(px(radius)),
            BarEdge::Top => b.rounded_b(px(radius)),
            BarEdge::Left => b.rounded_r(px(radius)),
            BarEdge::Right => b.rounded_l(px(radius)),
        }
    };

    let mut wrap = div().absolute().flex();
    wrap = match spec.edge {
        BarEdge::Bottom => wrap
            .bottom(px(gap))
            .left(px(gap))
            .right(px(gap))
            .h(px(thick))
            .flex_row(),
        BarEdge::Top => wrap
            .top(px(gap))
            .left(px(gap))
            .right(px(gap))
            .h(px(thick))
            .flex_row(),
        BarEdge::Left => wrap
            .left(px(gap))
            .top(px(gap))
            .bottom(px(gap))
            .w(px(thick))
            .flex_col(),
        BarEdge::Right => wrap
            .right(px(gap))
            .top(px(gap))
            .bottom(px(gap))
            .w(px(thick))
            .flex_col(),
    };
    wrap = match spec.align {
        BarAlign::Start => wrap.justify_start(),
        BarAlign::Center => wrap.justify_center(),
        BarAlign::End => wrap.justify_end(),
    };
    let used = thick + gap * 2.0;
    let mut ins = Insets::default();
    match spec.edge {
        BarEdge::Bottom => ins.bottom = used,
        BarEdge::Top => ins.top = used,
        BarEdge::Left => ins.left = used,
        BarEdge::Right => ins.right = used,
    }
    (wrap.child(b.children(icons)), ins)
}

fn mock_window(m: &Material, scale: f32, width: f32, height: f32) -> Div {
    let line = |w: f32| {
        div()
            .h(px(6.0 * scale * 1.6))
            .w(relative(w))
            .rounded_full()
            .bg(m.ink_dim)
    };
    div()
        .absolute()
        .w(px(width))
        .h(px(height))
        .rounded(px(m.radius.max(2.0)))
        .overflow_hidden()
        .bg(m.bg)
        .shadow(m.shadows.clone())
        .child(
            div()
                .h(px(height * 0.11))
                .px(px(8.0 * scale * 1.6))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0 * scale * 1.6))
                .children((0..3).map(|_| {
                    div()
                        .size(px(6.0 * scale * 1.6))
                        .rounded_full()
                        .bg(m.ink_dim)
                })),
        )
        .child(
            div()
                .p(px(14.0 * scale * 1.6))
                .flex()
                .flex_col()
                .gap(px(8.0 * scale * 1.6))
                .child(line(0.8))
                .child(line(0.95))
                .child(line(0.55))
                .child(
                    div()
                        .mt(px(6.0 * scale * 1.6))
                        .w(px(width * 0.26))
                        .h(px(height * 0.1))
                        .rounded(px((m.radius * 0.6).max(2.0)))
                        .bg(m.accent),
                ),
        )
}

fn widget(kind: WidgetKind, m: &Material, scale: f32, w: f32) -> Div {
    let u = scale * 1.6;
    let tile = div()
        .w(px(w))
        .p(px(8.0 * u))
        .rounded(px(m.radius.max(3.0)))
        .bg(m.bg)
        .shadow(m.shadows.clone())
        .flex()
        .flex_col()
        .gap(px(5.0 * u));
    match kind {
        WidgetKind::Clock => tile.child(
            div()
                .text_size(px((26.0 * u).max(8.0)))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(m.ink)
                .child("09:41"),
        ),
        WidgetKind::Calendar => tile.children((0..3).map(|r| {
            div()
                .flex()
                .flex_row()
                .gap(px(4.0 * u))
                .children((0..7).map(move |c| {
                    div()
                        .size(px(5.0 * u))
                        .rounded_full()
                        .bg(if r == 1 && c == 3 {
                            m.accent
                        } else {
                            m.ink_dim
                        })
                }))
        })),
        WidgetKind::SystemStats => tile.children([0.62_f32, 0.38, 0.8].map(|v| {
            div()
                .h(px(4.0 * u))
                .w_full()
                .rounded_full()
                .bg(m.ink_dim.opacity(0.4))
                .child(div().h_full().w(relative(v)).rounded_full().bg(m.accent))
        })),
        WidgetKind::NowPlaying => tile
            .flex_row()
            .items_center()
            .gap(px(7.0 * u))
            .child(
                div()
                    .size(px(22.0 * u))
                    .rounded(px(3.0 * u))
                    .bg(m.accent.opacity(0.8)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0 * u))
                    .flex_1()
                    .child(
                        div()
                            .h(px(4.0 * u))
                            .w(relative(0.9))
                            .rounded_full()
                            .bg(m.ink),
                    )
                    .child(
                        div()
                            .h(px(3.0 * u))
                            .w(relative(0.6))
                            .rounded_full()
                            .bg(m.ink_dim),
                    ),
            ),
    }
}

/// `width` px wide, 16:9, `corner` px rounded. `detailed` adds the fake window and widgets.
pub fn mock_screen(
    p: &Preset,
    image: Option<Arc<Image>>,
    width: f32,
    detailed: bool,
    corner: f32,
) -> Div {
    let height = width * 9.0 / 16.0;
    let scale = width / REFERENCE_W;
    let m = Material::new(p, scale, detailed);
    let (bar_el, ins) = bar(p, &m, scale);

    let mut frame = div()
        .relative()
        .w(px(width))
        .h(px(height))
        .flex_shrink_0()
        .overflow_hidden()
        .bg(theme::color(theme::SURFACE_2));
    if let Some(image) = image {
        frame = frame.child(
            // The image does not follow the frame's rounded clip, so it is rounded itself.
            img(ImageSource::Image(image))
                .size_full()
                .rounded(px(corner))
                .object_fit(ObjectFit::Cover),
        );
    }
    if detailed {
        let (ww, wh) = (width * 0.46, height * 0.5);
        frame = frame.child(
            mock_window(&m, scale, ww, wh)
                .left(px(width * 0.06 + ins.left))
                .top(px(height * 0.14 + ins.top)),
        );
        if !p.shell.widgets.is_empty() {
            let ww = width * 0.2;
            frame = frame.child(
                div()
                    .absolute()
                    .top(px(height * 0.08 + ins.top))
                    .right(px(width * 0.03 + ins.right))
                    .w(px(ww))
                    .flex()
                    .flex_col()
                    .gap(px(8.0 * scale * 1.6))
                    .children(p.shell.widgets.iter().map(|k| widget(*k, &m, scale, ww))),
            );
        }
    }
    frame.child(bar_el)
}
