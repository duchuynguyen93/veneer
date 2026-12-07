//! Design tokens (docs/DESIGN.md). Hex values are 0xRRGGBB. The chrome is neutral graphite; the
//! only colour is the selected preset's accent, lifted to stay readable on the background.

use gpui_kit::{App, Hsla, rgb};
use veneer_core::{Rgb, contrast_ratio, ensure_contrast};

pub const BG: u32 = 0x0B0C0F;
pub const STAGE: u32 = 0x101217;
pub const SURFACE: u32 = 0x15171C;
pub const SURFACE_2: u32 = 0x1C1F26;
pub const SURFACE_3: u32 = 0x242832;
pub const BORDER: u32 = 0x23272F;
pub const BORDER_STRONG: u32 = 0x313642;
pub const TEXT: u32 = 0xECEEF2;
pub const TEXT_2: u32 = 0xA3AAB6;
pub const TEXT_3: u32 = 0x6B7280;
pub const DANGER: u32 = 0xF87171;
pub const OK: u32 = 0x4ADE80;

pub const FONT: &str = "Inter";

pub fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn rgb_to_hsla(c: Rgb) -> Hsla {
    color(c.to_u32())
}

fn hex_rgb(hex: u32) -> Rgb {
    Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// The preset accent as used by the app UI: lightened until it has 3:1 contrast on the chrome.
pub fn ui_accent(accent: Rgb) -> Rgb {
    ensure_contrast(accent, hex_rgb(BG), 3.0)
}

pub fn ui_accent_color(accent: Rgb) -> Hsla {
    rgb_to_hsla(ui_accent(accent))
}

/// White or near-black text, whichever contrasts more with `c`.
pub fn on_color(c: Rgb) -> Hsla {
    let dark = hex_rgb(BG);
    if contrast_ratio(c, dark) >= contrast_ratio(c, Rgb(255, 255, 255)) {
        color(BG)
    } else {
        color(0xFFFFFF)
    }
}

/// Maps the tokens onto the gpui-component theme, whose widgets read their colours from it.
pub fn apply(cx: &mut App, accent: Rgb) {
    use gpui_kit::component::theme::{Theme, ThemeMode};

    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |t| {
        t.background = color(BG);
        t.foreground = color(TEXT);
        t.muted_foreground = color(TEXT_3);
        t.border = color(BORDER);
        t.input = color(BORDER);
        t.popover = color(SURFACE_3);
        t.popover_foreground = color(TEXT);
        t.secondary = color(SURFACE_3);
        t.muted = color(SURFACE_3);
        t.font_family = FONT.into();
        t.tokens.switch = color(SURFACE_3).into();
        t.tokens.switch_thumb = color(0xFFFFFF).into();
        t.tokens.slider_thumb = color(0xF5F6F8).into();
    });
    set_accent(cx, accent);
}

/// Re-tints the accent-driven widget colours (slider fill, focus ring).
pub fn set_accent(cx: &mut App, accent: Rgb) {
    use gpui_kit::component::theme::Theme;

    let a = ui_accent_color(accent);
    Theme::update(cx, |t| {
        t.primary = a;
        t.ring = a;
        t.tokens.slider_bar = a.into();
    });
}
