//! Cursors drawn by code: the shapes, the `.cur` / `.ani` writers and the registry values that
//! point Windows at them. Everything except the registry write runs on any platform, so the UI
//! can preview exactly what Windows will load.
//!
//! Shapes are designed on a 32 x 32 canvas (hotspots are even numbers there, so they land on a
//! whole pixel in every size). `Pixel` draws the same shapes on a 16 x 16 grid without smoothing
//! and scales up with nearest-neighbour.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path as SkPath, PathBuilder, Pixmap, Stroke,
    Transform,
};

use crate::accent::relative_luminance;
use crate::engine::fnv1a64;
use crate::error::CoreError;
use crate::model::{CursorSpec, CursorStyle, Rgb};
use crate::snapshot::{SettingKey, SettingValue};

/// Bump when a shape or the file layout changes: it is part of the folder hash, so new files are
/// written instead of reusing stale ones.
pub const GENERATOR_VERSION: u32 = 1;

/// Image sizes inside every `.cur` (Windows picks one by DPI and the Accessibility size).
pub const SIZES: [u32; 5] = [32, 48, 64, 96, 128];

/// Frames of an animated cursor (`.ani`).
pub const ANI_FRAMES: usize = 12;
/// Size of the one image in each `.ani` frame. Windows refuses (`LoadCursorFromFileW` returns
/// null, no error code) an `.ani` whose frames hold several images, as measured on Windows 11
/// in CI, so a frame is a single-image `.cur`. 48 px sits between 100% and 200% scaling.
pub const ANI_FRAME_SIZE: u32 = 48;
/// Display time of one frame, in jiffies (1/60 s).
const ANI_JIFFIES: u32 = 3;

const CANVAS: f32 = 32.0;
const PIXEL_GRID: u32 = 16;

/// The 17 cursor roles of `HKCU\Control Panel\Cursors`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CursorRole {
    Arrow,
    Help,
    AppStarting,
    Wait,
    Crosshair,
    IBeam,
    NWPen,
    No,
    SizeNS,
    SizeWE,
    SizeNWSE,
    SizeNESW,
    SizeAll,
    UpArrow,
    Hand,
    Pin,
    Person,
}

impl CursorRole {
    pub const ALL: [CursorRole; 17] = [
        Self::Arrow,
        Self::Help,
        Self::AppStarting,
        Self::Wait,
        Self::Crosshair,
        Self::IBeam,
        Self::NWPen,
        Self::No,
        Self::SizeNS,
        Self::SizeWE,
        Self::SizeNWSE,
        Self::SizeNESW,
        Self::SizeAll,
        Self::UpArrow,
        Self::Hand,
        Self::Pin,
        Self::Person,
    ];

    /// The five roles the inspector previews.
    pub const PREVIEW: [CursorRole; 5] = [
        Self::Arrow,
        Self::Hand,
        Self::IBeam,
        Self::Wait,
        Self::SizeAll,
    ];

    /// The value name under `HKCU\Control Panel\Cursors`.
    pub fn reg_name(self) -> &'static str {
        match self {
            Self::Arrow => "Arrow",
            Self::Help => "Help",
            Self::AppStarting => "AppStarting",
            Self::Wait => "Wait",
            Self::Crosshair => "Crosshair",
            Self::IBeam => "IBeam",
            Self::NWPen => "NWPen",
            Self::No => "No",
            Self::SizeNS => "SizeNS",
            Self::SizeWE => "SizeWE",
            Self::SizeNWSE => "SizeNWSE",
            Self::SizeNESW => "SizeNESW",
            Self::SizeAll => "SizeAll",
            Self::UpArrow => "UpArrow",
            Self::Hand => "Hand",
            Self::Pin => "Pin",
            Self::Person => "Person",
        }
    }

    pub fn key(self) -> SettingKey {
        match self {
            Self::Arrow => SettingKey::CursorArrow,
            Self::Help => SettingKey::CursorHelp,
            Self::AppStarting => SettingKey::CursorAppStarting,
            Self::Wait => SettingKey::CursorWait,
            Self::Crosshair => SettingKey::CursorCrosshair,
            Self::IBeam => SettingKey::CursorIBeam,
            Self::NWPen => SettingKey::CursorNWPen,
            Self::No => SettingKey::CursorNo,
            Self::SizeNS => SettingKey::CursorSizeNS,
            Self::SizeWE => SettingKey::CursorSizeWE,
            Self::SizeNWSE => SettingKey::CursorSizeNWSE,
            Self::SizeNESW => SettingKey::CursorSizeNESW,
            Self::SizeAll => SettingKey::CursorSizeAll,
            Self::UpArrow => SettingKey::CursorUpArrow,
            Self::Hand => SettingKey::CursorHand,
            Self::Pin => SettingKey::CursorPin,
            Self::Person => SettingKey::CursorPerson,
        }
    }

    /// Whether the role is an animation (`.ani`) rather than a single image (`.cur`).
    pub fn animated(self) -> bool {
        matches!(self, Self::Wait | Self::AppStarting)
    }

    /// `arrow.cur`, `wait.ani`, ...
    pub fn file_name(self) -> String {
        format!(
            "{}.{}",
            self.reg_name().to_ascii_lowercase(),
            if self.animated() { "ani" } else { "cur" }
        )
    }

    /// The active point on the 32 px canvas.
    pub fn hotspot32(self) -> (u32, u32) {
        match self {
            Self::Arrow | Self::Help | Self::AppStarting | Self::No | Self::Pin | Self::Person => {
                (4, 4)
            }
            Self::UpArrow => (16, 4),
            Self::NWPen => (4, 28),
            Self::Hand => (12, 4),
            Self::Wait
            | Self::Crosshair
            | Self::IBeam
            | Self::SizeNS
            | Self::SizeWE
            | Self::SizeNWSE
            | Self::SizeNESW
            | Self::SizeAll => (16, 16),
        }
    }

    /// The active point inside the `size` px image.
    pub fn hotspot(self, size: u32) -> (u32, u32) {
        let (x, y) = self.hotspot32();
        let at = |v: u32| (v * size / 32).min(size - 1);
        (at(x), at(y))
    }

    /// File name inside `C:\Windows\Cursors` of the stock Windows 11 scheme; `None`: the role is
    /// empty there (Windows draws its built-in cursor) or does not exist (`Pin`, `Person`).
    pub fn windows_file(self) -> Option<&'static str> {
        match self {
            Self::Arrow => Some("aero_arrow.cur"),
            Self::Help => Some("aero_helpsel.cur"),
            Self::AppStarting => Some("aero_working.ani"),
            Self::Wait => Some("aero_busy.ani"),
            Self::NWPen => Some("aero_pen.cur"),
            Self::No => Some("aero_unavail.cur"),
            Self::SizeNS => Some("aero_ns.cur"),
            Self::SizeWE => Some("aero_ew.cur"),
            Self::SizeNWSE => Some("aero_nwse.cur"),
            Self::SizeNESW => Some("aero_nesw.cur"),
            Self::SizeAll => Some("aero_move.cur"),
            Self::UpArrow => Some("aero_up.cur"),
            Self::Hand => Some("aero_link.cur"),
            Self::Crosshair | Self::IBeam | Self::Pin | Self::Person => None,
        }
    }
}

/// Every registry value of a cursor scheme, in the order they are written.
pub const CURSOR_KEYS: [SettingKey; 19] = [
    SettingKey::CursorScheme,
    SettingKey::CursorSchemeSource,
    SettingKey::CursorArrow,
    SettingKey::CursorHelp,
    SettingKey::CursorAppStarting,
    SettingKey::CursorWait,
    SettingKey::CursorCrosshair,
    SettingKey::CursorIBeam,
    SettingKey::CursorNWPen,
    SettingKey::CursorNo,
    SettingKey::CursorSizeNS,
    SettingKey::CursorSizeWE,
    SettingKey::CursorSizeNWSE,
    SettingKey::CursorSizeNESW,
    SettingKey::CursorSizeAll,
    SettingKey::CursorUpArrow,
    SettingKey::CursorHand,
    SettingKey::CursorPin,
    SettingKey::CursorPerson,
];

/// The look of a generated cursor set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct CursorLook {
    pub style: CursorStyle,
    pub fill: Rgb,
    pub outline: Rgb,
    pub accent: Rgb,
}

impl CursorLook {
    /// `None` for `Keep` and `WindowsDefault`.
    pub fn from_spec(spec: &CursorSpec) -> Option<CursorLook> {
        match spec {
            CursorSpec::Generated {
                style,
                fill,
                outline,
                accent,
            } => Some(CursorLook {
                style: *style,
                fill: *fill,
                outline: *outline,
                accent: *accent,
            }),
            _ => None,
        }
    }

    /// Black or white, whichever reads on the accent colour.
    fn on_accent(&self) -> Rgb {
        if relative_luminance(self.accent) > 0.4 {
            Rgb(0, 0, 0)
        } else {
            Rgb(255, 255, 255)
        }
    }

    /// Folder name under `cursors/`: spec + generator version.
    pub fn hash8(&self) -> String {
        let mut key = serde_json::to_vec(self).unwrap_or_default();
        key.extend_from_slice(format!("|v{GENERATOR_VERSION}").as_bytes());
        format!("{:08x}", fnv1a64(&key) as u32)
    }
}

// ---------------------------------------------------------------------------------------------
// Shapes

#[derive(Clone, Copy)]
enum Ink {
    Fill,
    Outline,
    Accent,
    OnAccent,
}

enum Geometry {
    /// A closed shape; the casing is a stroke around its edge.
    Closed(SkPath),
    /// A stroked line of this width; the casing is a wider stroke.
    Line(SkPath, f32),
}

struct Prim {
    geometry: Geometry,
    ink: Ink,
}

/// Primitives drawn together: all casings first, then all bodies, so overlapping parts of one
/// object (the two arrows of "move") merge without an outline between them.
struct Group {
    prims: Vec<Prim>,
    /// `false`: no casing, the group is a detail on top of something else.
    casing: bool,
}

fn closed(path: SkPath, ink: Ink) -> Prim {
    Prim {
        geometry: Geometry::Closed(path),
        ink,
    }
}

fn line(path: SkPath, width: f32, ink: Ink) -> Prim {
    Prim {
        geometry: Geometry::Line(path, width),
        ink,
    }
}

fn cased(prims: Vec<Prim>) -> Group {
    Group {
        prims,
        casing: true,
    }
}

fn plain(prims: Vec<Prim>) -> Group {
    Group {
        prims,
        casing: false,
    }
}

fn finish(b: PathBuilder) -> SkPath {
    // The shapes are fixed code; an empty path here is a bug in the generator.
    b.finish().expect("cursor shape is not empty")
}

fn polygon(points: &[(f32, f32)]) -> SkPath {
    let mut b = PathBuilder::new();
    b.move_to(points[0].0, points[0].1);
    for p in &points[1..] {
        b.line_to(p.0, p.1);
    }
    b.close();
    finish(b)
}

fn polyline(points: &[(f32, f32)]) -> SkPath {
    let mut b = PathBuilder::new();
    b.move_to(points[0].0, points[0].1);
    for p in &points[1..] {
        b.line_to(p.0, p.1);
    }
    finish(b)
}

fn circle(x: f32, y: f32, r: f32) -> SkPath {
    let mut b = PathBuilder::new();
    b.push_circle(x, y, r);
    finish(b)
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> SkPath {
    let mut b = PathBuilder::new();
    b.move_to(x + r, y);
    b.line_to(x + w - r, y);
    b.quad_to(x + w, y, x + w, y + r);
    b.line_to(x + w, y + h - r);
    b.quad_to(x + w, y + h, x + w - r, y + h);
    b.line_to(x + r, y + h);
    b.quad_to(x, y + h, x, y + h - r);
    b.line_to(x, y + r);
    b.quad_to(x, y, x + r, y);
    b.close();
    finish(b)
}

/// A circular arc as a polyline (`from`..`to` degrees, 0 = right, clockwise on screen).
fn arc(cx: f32, cy: f32, r: f32, from: f32, to: f32) -> SkPath {
    let steps = 16;
    let points: Vec<(f32, f32)> = (0..=steps)
        .map(|i| {
            let a = (from + (to - from) * i as f32 / steps as f32).to_radians();
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect();
    polyline(&points)
}

fn rotated(path: &SkPath, degrees: f32) -> SkPath {
    path.clone()
        .transform(Transform::from_rotate_at(degrees, 16.0, 16.0))
        .expect("rotation keeps the path finite")
}

fn arrow_path() -> SkPath {
    polygon(&[
        (4.0, 4.0),
        (4.0, 26.0),
        (10.0, 21.0),
        (14.0, 29.0),
        (18.0, 27.0),
        (14.0, 20.0),
        (22.0, 20.0),
    ])
}

fn arrow_group() -> Group {
    cased(vec![closed(arrow_path(), Ink::Fill)])
}

/// A round badge in the lower right corner, with its own casing.
fn badge() -> Prim {
    closed(circle(24.0, 24.0, 6.5), Ink::Accent)
}

fn double_arrow() -> SkPath {
    polygon(&[
        (16.0, 3.0),
        (23.0, 11.0),
        (18.0, 11.0),
        (18.0, 21.0),
        (23.0, 21.0),
        (16.0, 29.0),
        (9.0, 21.0),
        (14.0, 21.0),
        (14.0, 11.0),
        (9.0, 11.0),
    ])
}

/// The groups of one frame, bottom to top.
fn groups(role: CursorRole, frame: usize) -> Vec<Group> {
    let spin = (frame % ANI_FRAMES) as f32 * 30.0;
    match role {
        CursorRole::Arrow => vec![arrow_group()],
        CursorRole::Help => vec![
            arrow_group(),
            cased(vec![badge()]),
            plain(vec![
                {
                    let mut b = PathBuilder::new();
                    b.move_to(21.4, 21.6);
                    b.cubic_to(21.4, 18.6, 26.6, 18.6, 26.6, 21.8);
                    b.cubic_to(26.6, 23.6, 24.0, 23.6, 24.0, 25.4);
                    line(finish(b), 1.8, Ink::OnAccent)
                },
                closed(circle(24.0, 28.0, 1.0), Ink::OnAccent),
            ]),
        ],
        CursorRole::Pin => vec![
            arrow_group(),
            cased(vec![badge()]),
            plain(vec![
                closed(circle(24.0, 22.4, 2.4), Ink::OnAccent),
                closed(
                    polygon(&[(21.8, 23.4), (26.2, 23.4), (24.0, 28.6)]),
                    Ink::OnAccent,
                ),
            ]),
        ],
        CursorRole::Person => vec![
            arrow_group(),
            cased(vec![badge()]),
            plain(vec![closed(circle(24.0, 21.0, 2.0), Ink::OnAccent), {
                let mut b = PathBuilder::new();
                b.move_to(19.8, 28.6);
                b.cubic_to(19.8, 24.6, 28.2, 24.6, 28.2, 28.6);
                b.close();
                closed(finish(b), Ink::OnAccent)
            }]),
        ],
        CursorRole::No => vec![
            arrow_group(),
            cased(vec![badge()]),
            plain(vec![
                line(arc(24.0, 24.0, 4.2, 0.0, 360.0), 1.6, Ink::OnAccent),
                line(polyline(&[(21.0, 27.0), (27.0, 21.0)]), 1.6, Ink::OnAccent),
            ]),
        ],
        CursorRole::AppStarting => vec![
            arrow_group(),
            cased(vec![closed(circle(23.0, 23.0, 6.5), Ink::Fill)]),
            plain(vec![line(
                arc(23.0, 23.0, 3.4, spin, spin + 120.0),
                2.2,
                Ink::Accent,
            )]),
        ],
        CursorRole::Wait => vec![
            cased(vec![closed(circle(16.0, 16.0, 12.0), Ink::Fill)]),
            plain(vec![line(
                arc(16.0, 16.0, 7.0, spin, spin + 120.0),
                4.0,
                Ink::Accent,
            )]),
        ],
        CursorRole::Crosshair => vec![
            cased(vec![
                line(polyline(&[(16.0, 3.0), (16.0, 29.0)]), 2.0, Ink::Fill),
                line(polyline(&[(3.0, 16.0), (29.0, 16.0)]), 2.0, Ink::Fill),
            ]),
            plain(vec![closed(circle(16.0, 16.0, 2.2), Ink::Accent)]),
        ],
        CursorRole::IBeam => vec![cased(vec![
            line(polyline(&[(16.0, 6.0), (16.0, 26.0)]), 2.0, Ink::Fill),
            line(polyline(&[(11.0, 5.0), (21.0, 5.0)]), 2.0, Ink::Fill),
            line(polyline(&[(11.0, 27.0), (21.0, 27.0)]), 2.0, Ink::Fill),
        ])],
        CursorRole::NWPen => vec![
            cased(vec![closed(
                polygon(&[
                    (4.0, 28.0),
                    (6.0, 21.0),
                    (21.0, 6.0),
                    (26.0, 11.0),
                    (11.0, 26.0),
                ]),
                Ink::Fill,
            )]),
            plain(vec![line(
                polyline(&[(16.5, 10.5), (21.5, 15.5)]),
                2.4,
                Ink::Accent,
            )]),
        ],
        CursorRole::SizeNS => vec![cased(vec![closed(double_arrow(), Ink::Fill)])],
        CursorRole::SizeWE => vec![cased(vec![closed(
            rotated(&double_arrow(), 90.0),
            Ink::Fill,
        )])],
        CursorRole::SizeNWSE => vec![cased(vec![closed(
            rotated(&double_arrow(), -45.0),
            Ink::Fill,
        )])],
        CursorRole::SizeNESW => vec![cased(vec![closed(
            rotated(&double_arrow(), 45.0),
            Ink::Fill,
        )])],
        CursorRole::SizeAll => vec![cased(vec![closed(
            polygon(&[
                (16.0, 3.0),
                (21.0, 9.0),
                (18.0, 9.0),
                (18.0, 14.0),
                (23.0, 14.0),
                (23.0, 11.0),
                (29.0, 16.0),
                (23.0, 21.0),
                (23.0, 18.0),
                (18.0, 18.0),
                (18.0, 23.0),
                (21.0, 23.0),
                (16.0, 29.0),
                (11.0, 23.0),
                (14.0, 23.0),
                (14.0, 18.0),
                (9.0, 18.0),
                (9.0, 21.0),
                (3.0, 16.0),
                (9.0, 11.0),
                (9.0, 14.0),
                (14.0, 14.0),
                (14.0, 9.0),
                (11.0, 9.0),
            ]),
            Ink::Fill,
        )])],
        CursorRole::UpArrow => vec![cased(vec![closed(
            polygon(&[
                (16.0, 3.0),
                (24.0, 13.0),
                (19.0, 13.0),
                (19.0, 29.0),
                (13.0, 29.0),
                (13.0, 13.0),
                (8.0, 13.0),
            ]),
            Ink::Fill,
        )])],
        CursorRole::Hand => vec![
            cased(vec![
                closed(rrect(9.0, 3.0, 6.0, 17.0, 3.0), Ink::Fill),
                closed(rrect(15.0, 11.0, 5.0, 10.0, 2.5), Ink::Fill),
                closed(rrect(20.0, 12.0, 5.0, 9.0, 2.5), Ink::Fill),
                closed(rrect(4.0, 15.0, 7.0, 8.0, 3.5), Ink::Fill),
                closed(rrect(7.0, 16.0, 19.0, 12.0, 4.0), Ink::Fill),
            ]),
            plain(vec![
                line(polyline(&[(15.0, 13.0), (15.0, 18.0)]), 1.0, Ink::Outline),
                line(polyline(&[(20.0, 14.0), (20.0, 18.0)]), 1.0, Ink::Outline),
            ]),
        ],
    }
}

// ---------------------------------------------------------------------------------------------
// Rendering

struct StyleParams {
    /// Extra width of the casing stroke (visible outline is half of it, outside the shape).
    casing: f32,
    /// Fill-coloured stroke that rounds the corners of a body.
    soften: f32,
    join: LineJoin,
    cap: LineCap,
    anti_alias: bool,
}

fn params(style: CursorStyle) -> StyleParams {
    match style {
        CursorStyle::Classic => StyleParams {
            casing: 3.0,
            soften: 0.0,
            join: LineJoin::Miter,
            cap: LineCap::Butt,
            anti_alias: true,
        },
        CursorStyle::Rounded => StyleParams {
            casing: 4.5,
            soften: 1.5,
            join: LineJoin::Round,
            cap: LineCap::Round,
            anti_alias: true,
        },
        CursorStyle::Pixel => StyleParams {
            casing: 3.0,
            soften: 0.0,
            join: LineJoin::Miter,
            cap: LineCap::Butt,
            anti_alias: false,
        },
    }
}

fn color(rgb: Rgb) -> Color {
    Color::from_rgba8(rgb.0, rgb.1, rgb.2, 255)
}

fn ink_color(look: &CursorLook, ink: Ink) -> Color {
    color(match ink {
        Ink::Fill => look.fill,
        Ink::Outline => look.outline,
        Ink::Accent => look.accent,
        Ink::OnAccent => look.on_accent(),
    })
}

fn paint(c: Color, anti_alias: bool) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = anti_alias;
    p
}

/// Draws one frame onto a square pixmap of `px` pixels (premultiplied RGBA).
fn draw(role: CursorRole, look: &CursorLook, frame: usize, px: u32) -> Pixmap {
    let sp = params(look.style);
    let mut pm = Pixmap::new(px, px).expect("cursor size is not zero");
    let ts = Transform::from_scale(px as f32 / CANVAS, px as f32 / CANVAS);
    let stroke = |width: f32| Stroke {
        width,
        line_cap: sp.cap,
        line_join: sp.join,
        ..Stroke::default()
    };
    let outline = paint(ink_color(look, Ink::Outline), sp.anti_alias);
    for group in groups(role, frame) {
        if group.casing {
            for prim in &group.prims {
                match &prim.geometry {
                    Geometry::Closed(path) => {
                        pm.stroke_path(path, &outline, &stroke(sp.casing + sp.soften), ts, None)
                    }
                    Geometry::Line(path, w) => {
                        pm.stroke_path(path, &outline, &stroke(w + sp.casing), ts, None)
                    }
                }
            }
        }
        for prim in &group.prims {
            let p = paint(ink_color(look, prim.ink), sp.anti_alias);
            match &prim.geometry {
                Geometry::Closed(path) => {
                    if sp.soften > 0.0 {
                        pm.stroke_path(path, &p, &stroke(sp.soften), ts, None);
                    }
                    pm.fill_path(path, &p, FillRule::Winding, ts, None);
                }
                Geometry::Line(path, w) => pm.stroke_path(path, &p, &stroke(*w), ts, None),
            }
        }
    }
    pm
}

/// Straight (not premultiplied) RGBA, `size * size * 4` bytes, top row first.
pub fn frame_rgba(role: CursorRole, look: &CursorLook, size: u32, frame: usize) -> Vec<u8> {
    let size = size.max(1);
    if look.style != CursorStyle::Pixel {
        return draw(role, look, frame, size).take_demultiplied();
    }
    // Pixel: draw on the grid, then repeat each cell.
    let small = draw(role, look, frame, PIXEL_GRID).take_demultiplied();
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        let sy = y * PIXEL_GRID / size;
        for x in 0..size {
            let sx = x * PIXEL_GRID / size;
            let i = ((sy * PIXEL_GRID + sx) * 4) as usize;
            out.extend_from_slice(&small[i..i + 4]);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// File formats

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// One `.cur` image: BITMAPINFOHEADER (height doubled), 32-bit BGRA pixels bottom-up, then the
/// 1-bit AND mask (rows padded to 4 bytes). The mask is set where the pixel is transparent.
fn dib(rgba: &[u8], size: u32) -> Vec<u8> {
    let mask_row = size.div_ceil(32) * 4;
    let xor_len = size * size * 4;
    let mut out = Vec::with_capacity((40 + xor_len + mask_row * size) as usize);
    put_u32(&mut out, 40);
    put_u32(&mut out, size);
    put_u32(&mut out, size * 2);
    put_u16(&mut out, 1);
    put_u16(&mut out, 32);
    put_u32(&mut out, 0); // BI_RGB
    put_u32(&mut out, xor_len + mask_row * size);
    put_u32(&mut out, 0);
    put_u32(&mut out, 0);
    put_u32(&mut out, 0);
    put_u32(&mut out, 0);
    for y in (0..size).rev() {
        for x in 0..size {
            let i = ((y * size + x) * 4) as usize;
            out.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
        }
    }
    for y in (0..size).rev() {
        let mut row = vec![0u8; mask_row as usize];
        for x in 0..size {
            if rgba[((y * size + x) * 4 + 3) as usize] == 0 {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&row);
    }
    out
}

/// A `.cur` file: ICO container of type 2 holding one image per entry of [`SIZES`].
pub fn cur_bytes(role: CursorRole, look: &CursorLook, frame: usize) -> Vec<u8> {
    cur_bytes_sized(role, look, frame, &SIZES)
}

/// A `.cur` file with one image per entry of `sizes`.
pub fn cur_bytes_sized(
    role: CursorRole,
    look: &CursorLook,
    frame: usize,
    sizes: &[u32],
) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&s| dib(&frame_rgba(role, look, s, frame), s))
        .collect();
    let mut out = Vec::new();
    put_u16(&mut out, 0);
    put_u16(&mut out, 2);
    put_u16(&mut out, sizes.len() as u16);
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (&s, image) in sizes.iter().zip(&images) {
        let (hx, hy) = role.hotspot(s);
        out.push(s as u8);
        out.push(s as u8);
        out.push(0); // no palette
        out.push(0);
        put_u16(&mut out, hx as u16);
        put_u16(&mut out, hy as u16);
        put_u32(&mut out, image.len() as u32);
        put_u32(&mut out, offset);
        offset += image.len() as u32;
    }
    for image in &images {
        out.extend_from_slice(image);
    }
    out
}

/// RIFF chunk: id, size, data, padding to an even length (the size field excludes the padding).
fn chunk(out: &mut Vec<u8>, id: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(id);
    put_u32(out, data.len() as u32);
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}

/// An `.ani` file: RIFF `ACON` with the header, the per-step rate and a `fram` list of
/// single-image `.cur`s (see [`ANI_FRAME_SIZE`]).
pub fn ani_bytes(role: CursorRole, look: &CursorLook) -> Vec<u8> {
    let mut anih = Vec::new();
    put_u32(&mut anih, 36);
    put_u32(&mut anih, ANI_FRAMES as u32); // frames
    put_u32(&mut anih, ANI_FRAMES as u32); // steps
    put_u32(&mut anih, 0); // width, from the frames
    put_u32(&mut anih, 0);
    put_u32(&mut anih, 0); // bit count
    put_u32(&mut anih, 0); // planes
    put_u32(&mut anih, ANI_JIFFIES);
    put_u32(&mut anih, 1); // AF_ICON: the frames are icon data
    let mut rate = Vec::new();
    for _ in 0..ANI_FRAMES {
        put_u32(&mut rate, ANI_JIFFIES);
    }
    let mut frames = b"fram".to_vec();
    for f in 0..ANI_FRAMES {
        chunk(
            &mut frames,
            b"icon",
            &cur_bytes_sized(role, look, f, &[ANI_FRAME_SIZE]),
        );
    }
    let mut body = b"ACON".to_vec();
    chunk(&mut body, b"anih", &anih);
    chunk(&mut body, b"rate", &rate);
    chunk(&mut body, b"LIST", &frames);
    let mut out = Vec::new();
    chunk(&mut out, b"RIFF", &body);
    out
}

/// The file content of a role: `.ani` for the animated ones, `.cur` otherwise.
pub fn file_bytes(role: CursorRole, look: &CursorLook) -> Vec<u8> {
    if role.animated() {
        ani_bytes(role, look)
    } else {
        cur_bytes(role, look, 0)
    }
}

// ---------------------------------------------------------------------------------------------
// On disk

/// The generated files of one look: `<root>/<hash8>/<role>.cur|ani`. Written once (to a
/// temporary folder, then renamed) and reused while the look and the generator stay the same.
pub fn ensure_set(
    root: &Path,
    look: &CursorLook,
) -> Result<BTreeMap<CursorRole, PathBuf>, CoreError> {
    let dir = root.join(look.hash8());
    let files: BTreeMap<CursorRole, PathBuf> = CursorRole::ALL
        .iter()
        .map(|&r| (r, dir.join(r.file_name())))
        .collect();
    if files.values().all(|p| p.is_file()) {
        return Ok(files);
    }
    fs::create_dir_all(root)?;
    let tmp = root.join(format!("{}.tmp", look.hash8()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp)?;
    for &role in &CursorRole::ALL {
        fs::write(tmp.join(role.file_name()), file_bytes(role, look))?;
    }
    // A half-written folder from an older crash would otherwise block the rename.
    let _ = fs::remove_dir_all(&dir);
    fs::rename(&tmp, &dir)?;
    Ok(files)
}

/// Deletes every folder under `root` whose name is not in `keep` (and stray temporary ones).
pub fn prune(root: &Path, keep: &[String]) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() && !keep.contains(&name) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Registry values

/// What to write for a key: `Some` writes, `None` deletes.
pub type CursorWrite = (SettingKey, Option<SettingValue>);

/// The stock "Windows Default" scheme (values as measured on Windows 11 25H2). `Pin` and
/// `Person` do not exist there and are left out.
pub fn windows_default_values() -> Vec<CursorWrite> {
    let mut out = vec![
        (
            SettingKey::CursorScheme,
            Some(SettingValue::Str("Windows Default".into())),
        ),
        (SettingKey::CursorSchemeSource, Some(SettingValue::Dword(2))),
    ];
    for role in CursorRole::ALL {
        if matches!(role, CursorRole::Pin | CursorRole::Person) {
            continue;
        }
        let value = match role.windows_file() {
            Some(f) => SettingValue::ExpandStr(format!("%SystemRoot%\\cursors\\{f}")),
            None => SettingValue::Str(String::new()),
        };
        out.push((role.key(), Some(value)));
    }
    out
}

/// A scheme made of generated files. `Scheme Source` 1 = a scheme the user defined.
pub fn generated_values(name: &str, files: &BTreeMap<CursorRole, PathBuf>) -> Vec<CursorWrite> {
    let mut out = vec![
        (
            SettingKey::CursorScheme,
            Some(SettingValue::Str(name.to_string())),
        ),
        (SettingKey::CursorSchemeSource, Some(SettingValue::Dword(1))),
    ];
    for role in CursorRole::ALL {
        if let Some(path) = files.get(&role) {
            out.push((
                role.key(),
                Some(SettingValue::Str(path.display().to_string())),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(style: CursorStyle) -> CursorLook {
        CursorLook {
            style,
            fill: Rgb(0x20, 0x20, 0x20),
            outline: Rgb(0xFF, 0xFF, 0xFF),
            accent: Rgb(0xFF, 0x2D, 0x55),
        }
    }

    const STYLES: [CursorStyle; 3] = [
        CursorStyle::Classic,
        CursorStyle::Rounded,
        CursorStyle::Pixel,
    ];

    fn u16_at(b: &[u8], i: usize) -> u16 {
        u16::from_le_bytes([b[i], b[i + 1]])
    }

    fn u32_at(b: &[u8], i: usize) -> u32 {
        u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
    }

    struct Entry {
        size: u32,
        hot: (u32, u32),
        image: Vec<u8>,
    }

    /// Parses a `.cur` independently of the writer, checking every length on the way.
    fn parse_cur(b: &[u8]) -> Vec<Entry> {
        assert_eq!(u16_at(b, 0), 0, "reserved");
        assert_eq!(u16_at(b, 2), 2, "type 2 = cursor");
        let n = u16_at(b, 4) as usize;
        let mut end = 6 + 16 * n;
        let mut entries = Vec::new();
        for i in 0..n {
            let e = 6 + 16 * i;
            let (w, h) = (u32::from(b[e]), u32::from(b[e + 1]));
            assert_eq!(w, h);
            let len = u32_at(b, e + 8) as usize;
            let off = u32_at(b, e + 12) as usize;
            assert_eq!(off, end, "images follow each other");
            end = off + len;
            let image = b[off..off + len].to_vec();
            // BITMAPINFOHEADER.
            assert_eq!(u32_at(&image, 0), 40);
            assert_eq!(u32_at(&image, 4), w);
            assert_eq!(u32_at(&image, 8), h * 2, "height covers XOR and AND");
            assert_eq!(u16_at(&image, 12), 1);
            assert_eq!(u16_at(&image, 14), 32);
            assert_eq!(u32_at(&image, 16), 0);
            let mask_row = w.div_ceil(32) * 4;
            assert_eq!(len as u32, 40 + w * h * 4 + mask_row * h);
            entries.push(Entry {
                size: w,
                hot: (u32::from(u16_at(b, e + 4)), u32::from(u16_at(b, e + 6))),
                image,
            });
        }
        assert_eq!(end, b.len(), "no bytes after the last image");
        entries
    }

    impl Entry {
        /// Alpha of pixel (x, y), counted from the top.
        fn alpha(&self, x: u32, y: u32) -> u8 {
            let row = self.size - 1 - y;
            self.image[(40 + (row * self.size + x) * 4 + 3) as usize]
        }
    }

    #[test]
    fn cur_has_five_images_and_correct_hotspots() {
        for style in STYLES {
            for role in CursorRole::ALL {
                let bytes = cur_bytes(role, &look(style), 0);
                let entries = parse_cur(&bytes);
                assert_eq!(
                    entries.iter().map(|e| e.size).collect::<Vec<_>>(),
                    SIZES,
                    "{role:?}"
                );
                for e in &entries {
                    assert_eq!(e.hot, role.hotspot(e.size), "{role:?} at {}", e.size);
                    assert!(e.hot.0 < e.size && e.hot.1 < e.size);
                }
            }
        }
    }

    #[test]
    fn every_role_is_drawn_at_its_hotspot() {
        for style in STYLES {
            for role in CursorRole::ALL {
                let entries = parse_cur(&cur_bytes(role, &look(style), 0));
                for e in &entries {
                    let reach = e.size / 16 + 1;
                    let near = (e.hot.0.saturating_sub(reach)..=(e.hot.0 + reach).min(e.size - 1))
                        .any(|x| {
                            (e.hot.1.saturating_sub(reach)..=(e.hot.1 + reach).min(e.size - 1))
                                .any(|y| e.alpha(x, y) > 0)
                        });
                    assert!(
                        near,
                        "{role:?} {style:?} {}px is blank at the hotspot",
                        e.size
                    );
                }
            }
        }
    }

    #[test]
    fn roles_are_not_blank_and_differ() {
        let l = look(CursorStyle::Classic);
        let mut seen = Vec::new();
        for role in CursorRole::ALL {
            let px = frame_rgba(role, &l, 64, 0);
            let covered = px.chunks(4).filter(|p| p[3] > 0).count();
            assert!(covered > 64, "{role:?} covers only {covered} pixels");
            assert!(!seen.contains(&px), "{role:?} duplicates another role");
            seen.push(px);
        }
    }

    #[test]
    fn mask_marks_transparent_pixels() {
        let bytes = cur_bytes(CursorRole::Arrow, &look(CursorStyle::Classic), 0);
        let e = &parse_cur(&bytes)[0];
        let mask_row = e.size.div_ceil(32) * 4;
        let mask = &e.image[(40 + e.size * e.size * 4) as usize..];
        for y in 0..e.size {
            let row = e.size - 1 - y;
            for x in 0..e.size {
                let bit = mask[(row * mask_row + x / 8) as usize] & (0x80 >> (x % 8)) != 0;
                assert_eq!(bit, e.alpha(x, y) == 0, "({x},{y})");
            }
        }
    }

    fn role_hot(size: u32) -> (u32, u32) {
        CursorRole::Wait.hotspot(size)
    }

    #[test]
    fn ani_chunks_add_up() {
        let bytes = ani_bytes(CursorRole::Wait, &look(CursorStyle::Rounded));
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32_at(&bytes, 4) as usize, bytes.len() - 8);
        assert_eq!(&bytes[8..12], b"ACON");
        // anih
        assert_eq!(&bytes[12..16], b"anih");
        assert_eq!(u32_at(&bytes, 16), 36);
        assert_eq!(u32_at(&bytes, 20), 36, "cbSize");
        assert_eq!(u32_at(&bytes, 24), 12, "frames");
        assert_eq!(u32_at(&bytes, 28), 12, "steps");
        assert_eq!(u32_at(&bytes, 48), 3, "jiffies per frame");
        assert_eq!(u32_at(&bytes, 52), 1, "AF_ICON");
        // rate
        let mut at = 12 + 8 + 36;
        assert_eq!(&bytes[at..at + 4], b"rate");
        assert_eq!(u32_at(&bytes, at + 4), 48);
        at += 8 + 48;
        // LIST fram
        assert_eq!(&bytes[at..at + 4], b"LIST");
        let list_len = u32_at(&bytes, at + 4) as usize;
        assert_eq!(&bytes[at + 8..at + 12], b"fram");
        assert_eq!(at + 8 + list_len, bytes.len(), "the list ends the file");
        let mut p = at + 12;
        let mut frames = 0;
        while p < bytes.len() {
            assert_eq!(&bytes[p..p + 4], b"icon");
            let len = u32_at(&bytes, p + 4) as usize;
            assert_eq!(len % 2, 0, "cursor data is even sized, no padding needed");
            let cur = &bytes[p + 8..p + 8 + len];
            let images = parse_cur(cur);
            assert_eq!(images.len(), 1, "Windows only loads one image per frame");
            assert_eq!(images[0].size, ANI_FRAME_SIZE);
            assert_eq!(images[0].hot, role_hot(48));
            p += 8 + len;
            frames += 1;
        }
        assert_eq!(p, bytes.len());
        assert_eq!(frames, 12);
    }

    #[test]
    fn animation_frames_differ() {
        let l = look(CursorStyle::Classic);
        for role in [CursorRole::Wait, CursorRole::AppStarting] {
            assert_ne!(frame_rgba(role, &l, 32, 0), frame_rgba(role, &l, 32, 1));
            assert_eq!(frame_rgba(role, &l, 32, 0), frame_rgba(role, &l, 32, 12));
        }
    }

    #[test]
    fn same_spec_same_bytes() {
        for role in [CursorRole::Arrow, CursorRole::Wait, CursorRole::Hand] {
            let l = look(CursorStyle::Rounded);
            assert_eq!(file_bytes(role, &l), file_bytes(role, &l));
        }
        assert_eq!(
            look(CursorStyle::Pixel).hash8(),
            look(CursorStyle::Pixel).hash8()
        );
        assert_ne!(
            look(CursorStyle::Pixel).hash8(),
            look(CursorStyle::Classic).hash8()
        );
    }

    #[test]
    fn pixel_style_has_hard_edges() {
        let px = frame_rgba(CursorRole::Arrow, &look(CursorStyle::Pixel), 64, 0);
        // No half-transparent pixels, and 4 x 4 blocks.
        assert!(px.chunks(4).all(|p| p[3] == 0 || p[3] == 255));
        for y in 0..64usize {
            for x in 0..64usize {
                let a = &px[(y * 64 + x) * 4..][..4];
                let b = &px[((y / 4 * 4) * 64 + x / 4 * 4) * 4..][..4];
                assert_eq!(a, b);
            }
        }
        let soft = frame_rgba(CursorRole::Arrow, &look(CursorStyle::Classic), 64, 0);
        assert!(
            soft.chunks(4).any(|p| p[3] > 0 && p[3] < 255),
            "smooth edges"
        );
    }

    #[test]
    fn ensure_set_writes_once_and_prune_keeps_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("cursors");
        let l = look(CursorStyle::Classic);
        let files = ensure_set(&root, &l).unwrap();
        assert_eq!(files.len(), 17);
        assert!(files.values().all(|p| p.is_file()));
        assert_eq!(files[&CursorRole::Wait].file_name().unwrap(), "wait.ani");
        let stamp = fs::metadata(&files[&CursorRole::Arrow])
            .unwrap()
            .modified()
            .unwrap();
        let again = ensure_set(&root, &l).unwrap();
        assert_eq!(files, again);
        assert_eq!(
            fs::metadata(&again[&CursorRole::Arrow])
                .unwrap()
                .modified()
                .unwrap(),
            stamp,
            "second call reuses the files"
        );

        let other = ensure_set(&root, &look(CursorStyle::Pixel)).unwrap();
        let other_dir = other[&CursorRole::Arrow].parent().unwrap().to_path_buf();
        prune(&root, &[l.hash8()]);
        assert!(files[&CursorRole::Arrow].is_file());
        assert!(!other_dir.exists());
    }

    #[test]
    fn windows_default_values_match_the_probe() {
        let v: BTreeMap<_, _> = windows_default_values().into_iter().collect();
        assert_eq!(
            v[&SettingKey::CursorArrow],
            Some(SettingValue::ExpandStr(
                "%SystemRoot%\\cursors\\aero_arrow.cur".into()
            ))
        );
        assert_eq!(
            v[&SettingKey::CursorIBeam],
            Some(SettingValue::Str(String::new()))
        );
        assert_eq!(
            v[&SettingKey::CursorSchemeSource],
            Some(SettingValue::Dword(2))
        );
        assert!(!v.contains_key(&SettingKey::CursorPin));
        assert!(!v.contains_key(&SettingKey::CursorPerson));
        assert_eq!(v.len(), 17);
    }

    #[test]
    fn keys_cover_every_role_once() {
        assert!(CURSOR_KEYS.iter().all(|k| k.is_cursor()));
        for role in CursorRole::ALL {
            assert!(CURSOR_KEYS.contains(&role.key()));
        }
        let mut sorted = CURSOR_KEYS.to_vec();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 19);
    }
}
