//! Accent colour helpers: the 8-shade palette Windows stores and the packed colour formats.

use crate::model::Rgb;

/// Lightness of the darkest shade, `[6]`.
const DARKEST: f32 = 0.2;
/// `[7]` is not a shade: Windows 11 25H2 stores this fixed orange there for every accent
/// (seen with `veneer-probe` on a stock install: palette for #0078D4 ends in `F7 63 0C 00`).
const PALETTE_TAIL: Rgb = Rgb(0xF7, 0x63, 0x0C);

fn to_hsl(c: Rgb) -> (f32, f32, f32) {
    let (r, g, b) = (
        f32::from(c.0) / 255.0,
        f32::from(c.1) / 255.0,
        f32::from(c.2) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> Rgb {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0).floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgb(byte(r), byte(g), byte(b))
}

/// WCAG relative luminance, 0 (black) to 1 (white).
pub fn relative_luminance(c: Rgb) -> f32 {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
}

/// WCAG contrast ratio between two colours, 1..=21.
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Lightens `fg` (HSL lightness, hue and saturation kept) until it reaches `min_ratio` against
/// the dark background `bg`; returned unchanged if it already does. White is the ceiling.
pub fn ensure_contrast(fg: Rgb, bg: Rgb, min_ratio: f32) -> Rgb {
    if contrast_ratio(fg, bg) >= min_ratio {
        return fg;
    }
    let (h, s, mut l) = to_hsl(fg);
    let mut out = fg;
    while l < 1.0 {
        l = (l + 0.01).min(1.0);
        out = from_hsl(h, s, l);
        if contrast_ratio(out, bg) >= min_ratio {
            break;
        }
    }
    out
}

/// Lightness of a colour, 0..=1 (HSL).
pub fn lightness(c: Rgb) -> f32 {
    to_hsl(c).2
}

/// Eight shades from lightest to darkest. `[3]` is the accent itself, like Windows'
/// `AccentPalette`; `[0..3]` are lighter, `[4..7]` darker (`[6]` lightness 0.2), `[7]` is
/// Windows' fixed tail colour.
pub fn accent_palette(accent: Rgb) -> [Rgb; 8] {
    let (h, s, l) = to_hsl(accent);
    let light_end = (l + 0.04).clamp(0.9, 1.0);
    let dark_end = DARKEST.min(l);
    let mut out = [accent; 8];
    for (i, slot) in out.iter_mut().enumerate() {
        if i == 3 {
            continue;
        }
        if i == 7 {
            *slot = PALETTE_TAIL;
            continue;
        }
        let shade = if i < 3 {
            l + (light_end - l) * (3 - i) as f32 / 3.0
        } else {
            l - (l - dark_end) * (i - 3) as f32 / 3.0
        };
        *slot = from_hsl(h, s, shade);
    }
    out
}

/// Packed `0xAABBGGRR` (the layout of `ColorizationColor`-style registry values and COLORREF
/// with alpha).
pub fn to_abgr(c: Rgb, alpha: u8) -> u32 {
    (u32::from(alpha) << 24) | (u32::from(c.2) << 16) | (u32::from(c.1) << 8) | u32::from(c.0)
}

/// Packed `0xAARRGGBB`.
pub fn to_argb(c: Rgb, alpha: u8) -> u32 {
    (u32::from(alpha) << 24) | (u32::from(c.0) << 16) | (u32::from(c.1) << 8) | u32::from(c.2)
}

/// The 32-byte blob of `AccentPalette`: eight RGBA entries. Windows stores A = 0.
pub fn palette_bytes(p: &[Rgb; 8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, c) in p.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&[c.0, c.1, c.2, 0x00]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCENTS: [Rgb; 6] = [
        Rgb(0x0A, 0x84, 0xFF),
        Rgb(0xFF, 0x2D, 0x55),
        Rgb(0x7F, 0xD3, 0xFF),
        Rgb(0x00, 0x00, 0x80),
        Rgb(0x33, 0x33, 0x33),
        Rgb(0x88, 0xC0, 0xD0),
    ];

    #[test]
    fn palette_keeps_accent_at_index_3() {
        for a in ACCENTS {
            assert_eq!(accent_palette(a)[3], a);
        }
    }

    #[test]
    fn palette_lightness_decreases() {
        for a in ACCENTS {
            let p = accent_palette(a);
            assert_eq!(p[7], PALETTE_TAIL);
            for w in p[..7].windows(2) {
                // Tolerance covers the u8 rounding of each shade.
                assert!(
                    lightness(w[1]) <= lightness(w[0]) + 0.01,
                    "{a:?}: {:?} then {:?}",
                    w[0],
                    w[1]
                );
            }
            assert!(lightness(p[0]) > lightness(p[6]));
            assert!(lightness(p[6]) <= 0.21);
        }
    }

    #[test]
    fn contrast_helpers() {
        let bg = Rgb(0x0B, 0x0C, 0x0F);
        assert!((relative_luminance(Rgb(255, 255, 255)) - 1.0).abs() < 1e-4);
        assert!(relative_luminance(Rgb(0, 0, 0)).abs() < 1e-6);
        assert!(contrast_ratio(Rgb(255, 255, 255), Rgb(0, 0, 0)) > 20.9);
        // Already readable colours are untouched.
        assert_eq!(
            ensure_contrast(Rgb(0xFF, 0x2D, 0x55), bg, 3.0),
            Rgb(0xFF, 0x2D, 0x55)
        );
        // Dark accents (Retro 95 navy, Paper grey) are lifted to 3:1 and keep their hue family.
        for dark in [Rgb(0x00, 0x00, 0x80), Rgb(0x33, 0x33, 0x33)] {
            let fixed = ensure_contrast(dark, bg, 3.0);
            assert!(contrast_ratio(fixed, bg) >= 3.0, "{dark:?} -> {fixed:?}");
            assert!(lightness(fixed) > lightness(dark));
        }
        // Black cannot be reached by lightening; white is the ceiling and always passes.
        assert!(contrast_ratio(ensure_contrast(Rgb(0, 0, 0), bg, 3.0), bg) >= 3.0);
    }

    #[test]
    fn packed_colours() {
        assert_eq!(to_abgr(Rgb(0x0A, 0x84, 0xFF), 0xFF), 0xFFFF840A);
        assert_eq!(to_argb(Rgb(0x0A, 0x84, 0xFF), 0xFF), 0xFF0A84FF);
    }

    #[test]
    fn palette_blob_layout() {
        let p = accent_palette(Rgb(0x0A, 0x84, 0xFF));
        let bytes = palette_bytes(&p);
        assert_eq!(bytes.len(), 32);
        assert_eq!(&bytes[12..16], &[0x0A, 0x84, 0xFF, 0x00]);
        assert!(bytes.chunks(4).all(|c| c[3] == 0));
    }
}
