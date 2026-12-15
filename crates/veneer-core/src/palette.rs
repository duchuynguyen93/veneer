//! Picks an accent colour from a picture.

use image::{RgbaImage, imageops};

use crate::model::Rgb;

/// The picture is shrunk to this many pixels a side first: enough to find the dominant colour,
/// and a 4K wallpaper costs next to nothing.
const SAMPLE_SIDE: u32 = 64;
/// Hue buckets of the histogram (10 degrees each).
const HUE_BINS: usize = 36;
/// Pixels below this saturation are greys; below this value they are black.
const MIN_SATURATION: f32 = 0.25;
const MIN_VALUE: f32 = 0.2;
/// The accent is pulled into this range so it stays readable as a UI colour.
const ACCENT_SATURATION: (f32, f32) = (0.55, 0.95);
const ACCENT_VALUE: (f32, f32) = (0.6, 0.95);

/// (hue in degrees `[0, 360)`, saturation, value), all but the hue in `[0, 1]`.
fn to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d <= f32::EPSILON {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max <= f32::EPSILON { 0.0 } else { d / max };
    (h, s, max)
}

fn from_hsv(h: f32, s: f32, v: f32) -> Rgb {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgb(byte(r), byte(g), byte(b))
}

/// The accent colour that suits `img`: the hue that dominates among the colourful pixels,
/// where saturated, medium-bright pixels count most. Greys, near-black and transparent pixels
/// are ignored. `fallback` is returned when nothing colourful is left (a grey picture).
pub fn accent_from_image(img: &RgbaImage, fallback: Rgb) -> Rgb {
    if img.width() == 0 || img.height() == 0 {
        return fallback;
    }
    let small = imageops::resize(
        img,
        SAMPLE_SIDE,
        SAMPLE_SIDE,
        imageops::FilterType::Triangle,
    );
    // Per hue bin: total weight and the weight-summed colour.
    let mut bins = [(0.0f32, [0.0f32; 3]); HUE_BINS];
    for px in small.pixels() {
        let [r, g, b, a] = px.0;
        if a < 128 {
            continue;
        }
        let (rf, gf, bf) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
        let (h, s, v) = to_hsv(rf, gf, bf);
        if s < MIN_SATURATION || v < MIN_VALUE {
            continue;
        }
        // Medium brightness (about 0.65) is worth the most; blown-out and dark pixels less.
        let value_weight = (1.0 - (v - 0.65).abs() * 1.5).max(0.1);
        let w = s * s * value_weight;
        let bin = ((h / 360.0 * HUE_BINS as f32) as usize).min(HUE_BINS - 1);
        let slot = &mut bins[bin];
        slot.0 += w;
        slot.1[0] += rf * w;
        slot.1[1] += gf * w;
        slot.1[2] += bf * w;
    }
    // A hue also gets a share of its neighbours, so one wide colour beats two split bins.
    let score = |i: usize| {
        bins[i].0 + 0.5 * (bins[(i + 1) % HUE_BINS].0 + bins[(i + HUE_BINS - 1) % HUE_BINS].0)
    };
    let Some(best) = (0..HUE_BINS).max_by(|a, b| score(*a).total_cmp(&score(*b))) else {
        return fallback;
    };
    let (weight, sum) = bins[best];
    if weight <= 0.0 {
        return fallback;
    }
    let (h, s, v) = to_hsv(sum[0] / weight, sum[1] / weight, sum[2] / weight);
    from_hsv(
        h,
        s.clamp(ACCENT_SATURATION.0, ACCENT_SATURATION.1),
        v.clamp(ACCENT_VALUE.0, ACCENT_VALUE.1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn solid(w: u32, h: u32, c: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba(c))
    }

    const FALLBACK: Rgb = Rgb(1, 2, 3);

    #[test]
    fn a_red_picture_gives_red() {
        let Rgb(r, g, b) = accent_from_image(&solid(200, 100, [220, 30, 40, 255]), FALLBACK);
        assert!(r > 180 && g < 80 && b < 80, "{r} {g} {b}");
    }

    #[test]
    fn a_grey_picture_falls_back() {
        for c in [[128, 128, 128, 255], [0, 0, 0, 255], [250, 250, 250, 255]] {
            assert_eq!(accent_from_image(&solid(80, 80, c), FALLBACK), FALLBACK);
        }
        assert_eq!(
            accent_from_image(&solid(80, 80, [255, 0, 0, 0]), FALLBACK),
            FALLBACK
        );
        assert_eq!(accent_from_image(&RgbaImage::new(0, 0), FALLBACK), FALLBACK);
    }

    #[test]
    fn colour_beats_a_grey_background() {
        // Mostly grey, with a blue patch.
        let mut img = solid(128, 128, [120, 120, 120, 255]);
        for y in 20..70 {
            for x in 20..70 {
                img.put_pixel(x, y, Rgba([30, 90, 230, 255]));
            }
        }
        let Rgb(r, _, b) = accent_from_image(&img, FALLBACK);
        assert!(b > 180 && r < 100, "{r} {b}");
    }

    #[test]
    fn the_larger_vivid_area_wins() {
        let mut img = solid(100, 100, [40, 200, 60, 255]);
        for y in 0..100 {
            for x in 0..15 {
                img.put_pixel(x, y, Rgba([230, 40, 40, 255]));
            }
        }
        let Rgb(r, g, _) = accent_from_image(&img, FALLBACK);
        assert!(g > r, "{r} {g}");
    }

    #[test]
    fn the_accent_stays_readable() {
        // A very dark but saturated navy is lifted into the accent range.
        let Rgb(r, g, b) = accent_from_image(&solid(64, 64, [10, 20, 60, 255]), FALLBACK);
        assert!(b >= 150 && b > r && b > g, "{r} {g} {b}");
    }
}
