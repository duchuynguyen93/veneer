//! The mock desktop: wallpaper, the real Windows taskbar at the bottom and a fake window, drawn
//! from what an apply really changes (system look and the window style of other apps). The
//! `tweaks` and the Veneer Bar are not drawn: they are not applied yet. Used large on the stage
//! and small on preset thumbnails.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::*;
use veneer_core::{
    Backdrop, BorderStyle, CaptionStyle, CornerStyle, Preset, Rgb, SearchMode, TaskbarAlign,
    ThemeMode,
};

use crate::theme;

/// Reference desktop width the pixel values below are expressed against.
const REFERENCE_W: f32 = 1280.0;

/// The Windows 11 taskbar is not adjustable: a fixed height at the reference width.
const TASKBAR_H: f32 = 32.0;

/// Surface colours shared by the taskbar and the window.
struct Material {
    /// Taskbar surface.
    bar: Hsla,
    /// App window body.
    body: Hsla,
    ink: Hsla,
    ink_dim: Hsla,
    accent: Hsla,
}

impl Material {
    fn new(p: &Preset) -> Material {
        let look = &p.look;
        let dark_system = look.system_mode == ThemeMode::Dark;
        let dark_apps = look.apps_mode == ThemeMode::Dark;
        let base = |dark: bool| {
            if dark {
                theme::color(0x1C1D21)
            } else {
                theme::color(0xF4F5F7)
            }
        };
        // Transparency off makes the taskbar solid.
        let bar_alpha = if look.transparency { 0.82 } else { 1.0 };
        let accent = theme::rgb_to_hsla(look.accent);
        let bar = if look.accent_on_taskbar && dark_system {
            accent.opacity(bar_alpha)
        } else {
            base(dark_system).opacity(bar_alpha)
        };
        // A backdrop other than none lets the wallpaper show through the window.
        let body_alpha = match p.windows.backdrop {
            Backdrop::Default | Backdrop::None => 1.0,
            Backdrop::Mica | Backdrop::Tabbed => 0.78,
            Backdrop::Acrylic => 0.6,
        };
        let ink = if dark_system {
            theme::color(0xFFFFFF)
        } else {
            theme::color(0x23252B)
        };
        Material {
            bar,
            body: base(dark_apps).opacity(body_alpha),
            ink: ink.opacity(0.9),
            ink_dim: ink.opacity(0.45),
            accent,
        }
    }
}

/// The taskbar: Start, search, Task view and a few apps, centred or left as the preset says.
fn taskbar(p: &Preset, m: &Material, scale: f32) -> Div {
    let look = &p.look;
    let h = (TASKBAR_H * scale).max(8.0);
    let icon = h * 0.5;
    let gap = icon * 0.55;
    let ink = if look.accent_on_taskbar && look.system_mode == ThemeMode::Dark {
        theme::on_color(look.accent)
    } else {
        m.ink
    };
    let tile = |color: Hsla| {
        div()
            .size(px(icon))
            .flex_shrink_0()
            .rounded(px(icon * 0.25))
            .bg(color)
    };
    let search = match look.search {
        SearchMode::Hidden => None,
        SearchMode::Icon => Some(
            div()
                .size(px(icon))
                .flex_shrink_0()
                .rounded_full()
                .border_2()
                .border_color(ink.opacity(0.55)),
        ),
        SearchMode::Box | SearchMode::IconLabel => Some(
            div()
                .w(px(icon * 4.0))
                .h(px(icon))
                .flex_shrink_0()
                .rounded_full()
                .bg(ink.opacity(0.14))
                .flex()
                .items_center()
                .px(px(icon * 0.3))
                .child(
                    div()
                        .h(px(icon * 0.18))
                        .w(relative(0.55))
                        .rounded_full()
                        .bg(ink.opacity(0.4)),
                ),
        ),
    };
    let group = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(gap))
        .child(tile(ink.opacity(0.85)))
        .children(search)
        .children(look.show_task_view.then(|| tile(ink.opacity(0.4))))
        .children((0..4).map(|i| {
            tile(if i == 0 && !look.accent_on_taskbar {
                m.accent
            } else {
                ink.opacity(0.5)
            })
        }));
    let mut row = div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .h(px(h))
        .flex()
        .flex_row()
        .items_center()
        .px(px(gap))
        .bg(m.bar)
        .border_t_1()
        .border_color(m.ink_dim.opacity(0.2));
    // Widgets sit at the far left in Windows 11, whatever the alignment.
    if look.show_widgets {
        row = row.child(tile(ink.opacity(0.6)));
    }
    row = match look.taskbar_align {
        TaskbarAlign::Center => row.child(div().flex_1().flex().justify_center().child(group)),
        TaskbarAlign::Left => row.child(div().ml(px(gap)).child(group)),
    };
    row
}

fn rgb(c: Rgb) -> Hsla {
    theme::rgb_to_hsla(c)
}

/// An app window drawn from the preset's window style.
fn mock_window(p: &Preset, m: &Material, scale: f32, width: f32, height: f32) -> Div {
    let w = &p.windows;
    let u = scale * 1.6;
    let radius = match w.corners {
        CornerStyle::Square => 0.0,
        CornerStyle::Small => 4.0 * u,
        CornerStyle::Default | CornerStyle::Round => 8.0 * u,
    };
    let dark_title = w.dark_title || p.look.apps_mode == ThemeMode::Dark;
    let caption = match w.caption {
        CaptionStyle::Default => {
            if dark_title {
                theme::color(0x202124)
            } else {
                m.body
            }
        }
        CaptionStyle::Accent => m.accent,
        CaptionStyle::Color(c) => rgb(c),
    };
    let on_caption = match w.caption {
        CaptionStyle::Default if !dark_title => theme::color(0x23252B),
        CaptionStyle::Default => theme::color(0xFFFFFF),
        CaptionStyle::Accent => theme::on_color(p.look.accent),
        CaptionStyle::Color(c) => theme::on_color(c),
    };
    let border = match w.border {
        BorderStyle::Default => Some(m.ink_dim.opacity(0.35)),
        BorderStyle::None => None,
        BorderStyle::Accent => Some(m.accent),
        BorderStyle::Color(c) => Some(rgb(c)),
    };
    let line = |w: f32| {
        div()
            .h(px(6.0 * u))
            .w(relative(w))
            .rounded_full()
            .bg(m.ink_dim)
    };
    let mut frame = div()
        .absolute()
        .w(px(width))
        .h(px(height))
        .rounded(px(radius))
        .overflow_hidden()
        .bg(m.body)
        .border_color(border.unwrap_or_else(gpui_kit::transparent_black));
    frame = if border.is_some() {
        frame.border_2()
    } else {
        frame
    };
    frame
        .child(
            div()
                .h(px(height * 0.11))
                .px(px(8.0 * u))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0 * u))
                .bg(caption)
                .children((0..3).map(|_| {
                    div()
                        .size(px(6.0 * u))
                        .rounded_full()
                        .bg(on_caption.opacity(0.6))
                })),
        )
        .child(
            div()
                .p(px(14.0 * u))
                .flex()
                .flex_col()
                .gap(px(8.0 * u))
                .child(line(0.8))
                .child(line(0.95))
                .child(line(0.55))
                .child(
                    div()
                        .mt(px(6.0 * u))
                        .w(px(width * 0.26))
                        .h(px(height * 0.1))
                        .rounded(px((radius * 0.6).max(2.0)))
                        .bg(m.accent),
                ),
        )
}

/// `width` px wide, 16:9, `corner` px rounded. `detailed` adds the fake window.
pub fn mock_screen(
    p: &Preset,
    image: Option<Arc<Image>>,
    width: f32,
    detailed: bool,
    corner: f32,
) -> Div {
    let height = width * 9.0 / 16.0;
    let scale = width / REFERENCE_W;
    let m = Material::new(p);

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
            mock_window(p, &m, scale, ww, wh)
                .left(px(width * 0.06))
                .top(px(height * 0.14)),
        );
    }
    frame.child(taskbar(p, &m, scale))
}
