//! Procedural wallpapers. Everything is expressed in resolution-independent units (fractions of
//! the image height) so a 384x216 preview looks like the 4K result.
//!
//! Output is deterministic: the same spec and size always give the same pixels. The PRNG is
//! SplitMix64 and the dither/grain noise is a stateless integer hash of the pixel position.

use image::RgbImage;
use serde::{Deserialize, Serialize};

use crate::model::Rgb;

/// How to paint a wallpaper. Lengths (`width`, `gap`) are fractions of the image height.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum WallpaperSpec {
    Solid {
        color: Rgb,
        grain: f32,
    },
    Linear {
        stops: Vec<Rgb>,
        angle_deg: f32,
    },
    /// Large soft Gaussian blobs (one per colour after the first) over a base of the first colour.
    Mesh {
        colors: Vec<Rgb>,
        seed: u64,
    },
    /// Diagonal stripes with a vignette.
    Stripes {
        bg: Rgb,
        stripe: Rgb,
        angle_deg: f32,
        width: f32,
        gap: f32,
    },
    /// An existing image file, used as is when applying. Previews load and resize it, falling
    /// back to a blue gradient when it cannot be read (e.g. a Windows path on another OS).
    File {
        path: String,
    },
    /// Sunset sky, striped sun, perspective grid.
    Synthwave {
        sky_top: Rgb,
        sky_bottom: Rgb,
        sun_top: Rgb,
        sun_bottom: Rgb,
        grid: Rgb,
    },
    /// Night gradient with glowing curtains.
    Aurora {
        base_top: Rgb,
        base_bottom: Rgb,
        bands: Vec<Rgb>,
        seed: u64,
    },
}

impl WallpaperSpec {
    /// Gradient stops kept; more add nothing visible.
    pub const MAX_STOPS: usize = 16;
    /// Mesh colours kept: the base plus one blob each for the five anchors.
    pub const MAX_MESH_COLORS: usize = 6;
    /// Aurora bands kept. Every band costs a pass over every pixel, so a file with thousands
    /// of them would freeze rendering.
    pub const MAX_BANDS: usize = 8;
    /// Stripe `width` bounds, in image heights.
    pub const STRIPE_WIDTH_RANGE: (f32, f32) = (0.001, 2.0);
    /// Stripe `gap` bounds, in image heights.
    pub const STRIPE_GAP_RANGE: (f32, f32) = (0.001, 4.0);
    /// Angles are bounded so a hostile file cannot feed trigonometry huge or NaN values.
    pub const ANGLE_RANGE: (f32, f32) = (-720.0, 720.0);

    /// The spec with every parameter that drives render time or memory bounded, for specs that
    /// come from files other people made. Values the built-in presets use are untouched, so
    /// they render byte for byte as before. `File` paths are validated elsewhere.
    pub fn clamped(&self) -> WallpaperSpec {
        let fix = |v: f32, (lo, hi): (f32, f32), fallback: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                fallback
            }
        };
        let cap = |v: &[Rgb], n: usize| v.iter().copied().take(n).collect::<Vec<_>>();
        match self {
            WallpaperSpec::Solid { color, grain } => WallpaperSpec::Solid {
                color: *color,
                grain: fix(*grain, (0.0, 1.0), 0.0),
            },
            WallpaperSpec::Linear { stops, angle_deg } => WallpaperSpec::Linear {
                stops: cap(stops, Self::MAX_STOPS),
                angle_deg: fix(*angle_deg, Self::ANGLE_RANGE, 0.0),
            },
            WallpaperSpec::Mesh { colors, seed } => WallpaperSpec::Mesh {
                colors: cap(colors, Self::MAX_MESH_COLORS),
                seed: *seed,
            },
            WallpaperSpec::Stripes {
                bg,
                stripe,
                angle_deg,
                width,
                gap,
            } => WallpaperSpec::Stripes {
                bg: *bg,
                stripe: *stripe,
                angle_deg: fix(*angle_deg, Self::ANGLE_RANGE, 0.0),
                width: fix(*width, Self::STRIPE_WIDTH_RANGE, 0.06),
                gap: fix(*gap, Self::STRIPE_GAP_RANGE, 0.2),
            },
            WallpaperSpec::Aurora {
                base_top,
                base_bottom,
                bands,
                seed,
            } => WallpaperSpec::Aurora {
                base_top: *base_top,
                base_bottom: *base_bottom,
                bands: cap(bands, Self::MAX_BANDS),
                seed: *seed,
            },
            WallpaperSpec::File { .. } | WallpaperSpec::Synthwave { .. } => self.clone(),
        }
    }
}

type Vec3 = [f32; 3];

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)`.
    fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

/// Stateless noise in `[-0.5, 0.5)` for a pixel.
fn noise(x: u32, y: u32) -> f32 {
    let mut z = (u64::from(x) << 32 | u64::from(y)).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 40) as f32 / (1u64 << 24) as f32 - 0.5
}

fn vec(c: Rgb) -> Vec3 {
    [f32::from(c.0), f32::from(c.1), f32::from(c.2)]
}

fn lerp(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn scale(a: Vec3, k: f32) -> Vec3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Piecewise-linear gradient over evenly spaced stops, `t` in `0..=1`.
fn gradient(stops: &[Vec3], t: f32) -> Vec3 {
    match stops {
        [] => [0.0; 3],
        [only] => *only,
        _ => {
            let pos = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
            let i = (pos.floor() as usize).min(stops.len() - 2);
            lerp(stops[i], stops[i + 1], pos - i as f32)
        }
    }
}

struct Blob {
    center: (f32, f32),
    sigma: f32,
    color: Vec3,
}

struct Band {
    color: Vec3,
    y0: f32,
    amp1: f32,
    amp2: f32,
    freq1: f32,
    freq2: f32,
    ph1: f32,
    ph2: f32,
    streak_freq: f32,
    streak_ph: f32,
    thickness: f32,
}

/// A spec with everything resolution-independent precomputed.
enum Painter {
    Solid {
        color: Vec3,
        grain: f32,
    },
    Linear {
        stops: Vec<Vec3>,
        dir: (f32, f32),
    },
    Mesh {
        base: Vec3,
        blobs: Vec<Blob>,
    },
    Stripes {
        bg: Vec3,
        stripe: Vec3,
        dir: (f32, f32),
        width: f32,
        period: f32,
    },
    Image {
        img: RgbImage,
    },
    Synthwave {
        sky: [Vec3; 2],
        sun: [Vec3; 2],
        grid: Vec3,
    },
    Aurora {
        base: [Vec3; 2],
        bands: Vec<Band>,
    },
}

impl Painter {
    fn new(spec: &WallpaperSpec, aspect: f32, size: (u32, u32)) -> Painter {
        match spec {
            WallpaperSpec::Solid { color, grain } => Painter::Solid {
                color: vec(*color),
                grain: grain.clamp(0.0, 1.0),
            },
            WallpaperSpec::Linear { stops, angle_deg } => {
                let a = angle_deg.to_radians();
                Painter::Linear {
                    stops: stops.iter().map(|c| vec(*c)).collect(),
                    dir: (a.sin(), -a.cos()),
                }
            }
            WallpaperSpec::Mesh { colors, seed } => {
                let mut rng = SplitMix64(*seed);
                let base = colors.first().map_or([0.0; 3], |c| vec(*c));
                // Spread anchors (in 0..1 of each axis) so blobs do not pile up; the seed only
                // jitters them.
                const ANCHORS: [(f32, f32); 5] = [
                    (0.12, 0.2),
                    (0.88, 0.25),
                    (0.3, 0.9),
                    (0.85, 0.85),
                    (0.5, 0.5),
                ];
                let blobs = colors
                    .iter()
                    .skip(1)
                    .take(5)
                    .enumerate()
                    .map(|(i, c)| Blob {
                        center: (
                            (ANCHORS[i].0 + rng.range(-0.1, 0.1)) * aspect,
                            ANCHORS[i].1 + rng.range(-0.1, 0.1),
                        ),
                        sigma: rng.range(0.24, 0.34),
                        color: vec(*c),
                    })
                    .collect();
                Painter::Mesh { base, blobs }
            }
            WallpaperSpec::Stripes {
                bg,
                stripe,
                angle_deg,
                width,
                gap,
            } => {
                let a = angle_deg.to_radians();
                let width = width.max(0.001);
                Painter::Stripes {
                    bg: vec(*bg),
                    stripe: vec(*stripe),
                    dir: (-a.sin(), a.cos()),
                    width,
                    period: width + gap.max(0.001),
                }
            }
            WallpaperSpec::File { path } => match load_file(path, size) {
                Some(img) => Painter::Image { img },
                None => Painter::Linear {
                    stops: vec![
                        [0.0, 0x4A as f32, 0xB8 as f32],
                        [0x7F as f32, 0xC4 as f32, 0xFF as f32],
                    ],
                    dir: (0.5, -0.87),
                },
            },
            WallpaperSpec::Synthwave {
                sky_top,
                sky_bottom,
                sun_top,
                sun_bottom,
                grid,
            } => Painter::Synthwave {
                sky: [vec(*sky_top), vec(*sky_bottom)],
                sun: [vec(*sun_top), vec(*sun_bottom)],
                grid: vec(*grid),
            },
            WallpaperSpec::Aurora {
                base_top,
                base_bottom,
                bands,
                seed,
            } => {
                let mut rng = SplitMix64(*seed);
                let n = bands.len().max(1) as f32;
                let bands = bands
                    .iter()
                    .enumerate()
                    .map(|(i, c)| Band {
                        color: vec(*c),
                        y0: 0.22 + 0.34 * (i as f32 + rng.range(0.0, 0.6)) / n,
                        amp1: rng.range(0.05, 0.1),
                        amp2: rng.range(0.02, 0.05),
                        freq1: rng.range(1.2, 2.4),
                        freq2: rng.range(3.0, 5.5),
                        ph1: rng.range(0.0, std::f32::consts::TAU),
                        ph2: rng.range(0.0, std::f32::consts::TAU),
                        streak_freq: rng.range(8.0, 14.0),
                        streak_ph: rng.range(0.0, std::f32::consts::TAU),
                        thickness: rng.range(0.1, 0.16),
                    })
                    .collect();
                Painter::Aurora {
                    base: [vec(*base_top), vec(*base_bottom)],
                    bands,
                }
            }
        }
    }

    /// Whether the gradient needs dither against 8-bit banding.
    fn dithers(&self) -> bool {
        !matches!(self, Painter::Solid { .. })
    }

    /// Colour (0..=255 floats) at `(u, v)` in `0..=1`, aspect = width / height.
    fn color_at(&self, u: f32, v: f32, aspect: f32, px_h: f32) -> Vec3 {
        let (x, y) = (u * aspect, v);
        match self {
            Painter::Solid { color, .. } => *color,
            Painter::Linear { stops, dir } => {
                // Project onto the gradient axis so the first/last stop touch the corners.
                let extent = dir.0.abs() * aspect + dir.1.abs();
                let t = ((x - aspect / 2.0) * dir.0 + (y - 0.5) * dir.1) / extent + 0.5;
                gradient(stops, t)
            }
            Painter::Mesh { base, blobs } => {
                let mut c = *base;
                for b in blobs {
                    let (dx, dy) = (x - b.center.0, y - b.center.1);
                    let w = (-(dx * dx + dy * dy) / (2.0 * b.sigma * b.sigma)).exp();
                    c = lerp(c, b.color, w * 0.92);
                }
                c
            }
            Painter::Stripes {
                bg,
                stripe,
                dir,
                width,
                period,
            } => {
                let t = x * dir.0 + y * dir.1;
                let phase = t.rem_euclid(*period);
                let aa = 1.0 / px_h;
                // Soft edges on both sides of the stripe.
                let cover =
                    smoothstep(0.0, aa, phase) * (1.0 - smoothstep(*width, *width + aa, phase));
                let c = lerp(*bg, *stripe, cover);
                let (cx, cy) = ((x - aspect / 2.0) / (aspect / 2.0), (y - 0.5) / 0.5);
                let d = (cx * cx + cy * cy).sqrt() / 1.414;
                scale(c, 1.0 - 0.6 * smoothstep(0.35, 1.0, d))
            }
            Painter::Image { img } => {
                let ix = ((u * img.width() as f32) as u32).min(img.width() - 1);
                let iy = ((v * img.height() as f32) as u32).min(img.height() - 1);
                vec(Rgb(
                    img.get_pixel(ix, iy).0[0],
                    img.get_pixel(ix, iy).0[1],
                    img.get_pixel(ix, iy).0[2],
                ))
            }
            Painter::Synthwave { sky, sun, grid } => {
                synthwave(*sky, *sun, *grid, x, y, aspect, px_h)
            }
            Painter::Aurora { base, bands } => {
                let mut c = lerp(base[0], base[1], v);
                for b in bands {
                    let center = b.y0
                        + b.amp1 * (x * b.freq1 * 3.0 + b.ph1).sin()
                        + b.amp2 * (x * b.freq2 * 3.0 + b.ph2).sin();
                    let dy = (y - center) / b.thickness;
                    // Sharper lower edge, long fade upward, like a curtain.
                    let profile = if dy > 0.0 {
                        (-dy * dy * 2.2).exp()
                    } else {
                        (-dy * dy * 0.5).exp()
                    };
                    let streak = 0.7 + 0.3 * (x * b.streak_freq + b.streak_ph).sin();
                    c = add(c, scale(b.color, profile * streak * 0.75));
                }
                c
            }
        }
    }
}

const HORIZON: f32 = 0.58;
const SUN_CENTER: f32 = 0.43;
const SUN_RADIUS: f32 = 0.22;

fn synthwave(
    sky: [Vec3; 2],
    sun: [Vec3; 2],
    grid: Vec3,
    x: f32,
    y: f32,
    aspect: f32,
    px_h: f32,
) -> Vec3 {
    let aa = 1.2 / px_h;
    if y < HORIZON {
        let mut c = lerp(sky[0], sky[1], smoothstep(0.0, HORIZON, y).powf(0.9));
        let (dx, dy) = (x - aspect / 2.0, y - SUN_CENTER);
        let dist = (dx * dx + dy * dy).sqrt();
        // Soft halo behind the sun.
        c = add(
            c,
            scale(
                sun[1],
                0.35 * (-((dist / SUN_RADIUS) - 1.0).max(0.0) * 3.2).exp() * 0.6,
            ),
        );
        if dist < SUN_RADIUS + aa {
            let t = ((y - (SUN_CENTER - SUN_RADIUS)) / (2.0 * SUN_RADIUS)).clamp(0.0, 1.0);
            let mut cover = 1.0 - smoothstep(SUN_RADIUS - aa, SUN_RADIUS + aa, dist);
            // Horizontal slits in the lower half, thicker towards the bottom.
            let s = (y - SUN_CENTER) / SUN_RADIUS;
            if s > 0.08 {
                let k = s * 6.5;
                let slit = 0.12 + 0.4 * s;
                let f = k - k.floor();
                cover *= smoothstep(slit * 0.9, slit * 1.1, f);
            }
            c = lerp(c, lerp(sun[0], sun[1], t), cover);
        }
        // Glow on the horizon line.
        add(c, scale(sun[1], 0.3 * (-(HORIZON - y) * 22.0).exp()))
    } else {
        let d = ((y - HORIZON) / (1.0 - HORIZON)).max(1e-4);
        let ground = lerp(scale(sky[0], 0.55), scale(sky[0], 0.15), d.sqrt());
        let thick = 0.0016;
        // Horizontal lines: evenly spaced in depth z = 1/d.
        let z = 1.0 / d;
        let (zs, f) = (0.7, (z * 0.7).fract());
        let dz = f.min(1.0 - f) / zs;
        let h_line = 1.0 - smoothstep(0.0, thick + aa, dz * d * d * (1.0 - HORIZON));
        // Vertical lines converge towards the vanishing point.
        let lat = (x - aspect / 2.0) / d;
        let ks = 3.2;
        let f = (lat * ks + 0.5).fract();
        let dl = (f - 0.5).abs() / ks;
        let v_line = 1.0 - smoothstep(0.0, thick + aa, dl * d);
        let fade = smoothstep(0.0, 0.16, d);
        let strength = (h_line.max(v_line) * fade).clamp(0.0, 1.0);
        let c = lerp(ground, grid, strength);
        // Reflected glow just under the horizon.
        add(c, scale(sun[1], 0.28 * (-d * 18.0).exp()))
    }
}

/// Loads `path` and stretches it to the target size.
fn load_file(path: &str, (w, h): (u32, u32)) -> Option<RgbImage> {
    let img = image::open(path).ok()?.to_rgb8();
    if img.width() == 0 || img.height() == 0 {
        return None;
    }
    Some(image::imageops::resize(
        &img,
        w,
        h,
        image::imageops::FilterType::Triangle,
    ))
}

/// Renders `spec` at `width` x `height`. Zero sizes give an empty image.
pub fn render(spec: &WallpaperSpec, width: u32, height: u32) -> RgbImage {
    let mut img = RgbImage::new(width, height);
    if width == 0 || height == 0 {
        return img;
    }
    let aspect = width as f32 / height as f32;
    let painter = Painter::new(&spec.clamped(), aspect, (width, height));
    let grain = match &painter {
        Painter::Solid { grain, .. } => *grain,
        _ => 0.0,
    };
    let dither = painter.dithers();
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(16);
    let rows_per_chunk = (height as usize).div_ceil(threads).max(1);
    let row_bytes = width as usize * 3;

    std::thread::scope(|scope| {
        for (chunk_ix, chunk) in img.chunks_mut(rows_per_chunk * row_bytes).enumerate() {
            let painter = &painter;
            scope.spawn(move || {
                for (r, row) in chunk.chunks_mut(row_bytes).enumerate() {
                    let y = (chunk_ix * rows_per_chunk + r) as u32;
                    let v = (y as f32 + 0.5) / height as f32;
                    for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                        let x = x as u32;
                        let u = (x as f32 + 0.5) / width as f32;
                        let mut c = painter.color_at(u, v, aspect, height as f32);
                        if dither || grain > 0.0 {
                            // Dither is +-0.5 LSB; grain adds on top, in 0..=255 units.
                            let n = noise(x, y);
                            let amp = if dither { 1.0 } else { grain * 255.0 * 0.35 };
                            c = add(c, [n * amp; 3]);
                        }
                        for (dst, src) in px.iter_mut().zip(c) {
                            *dst = src.round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            });
        }
    });
    img
}
