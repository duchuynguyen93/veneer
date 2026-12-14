//! Preset model: what a "look" is made of.

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::wallpaper::WallpaperSpec;

/// 8-bit sRGB colour, serialized as `"#RRGGBB"`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }

    /// Parses `#RRGGBB` (the leading `#` is required).
    pub fn from_hex(s: &str) -> Result<Rgb, String> {
        let digits = s
            .strip_prefix('#')
            .ok_or_else(|| format!("colour {s:?} must start with '#'"))?;
        if digits.len() != 6 || !digits.is_ascii() {
            return Err(format!("colour {s:?} must be #RRGGBB"));
        }
        let channel = |i: usize| {
            u8::from_str_radix(&digits[i..i + 2], 16)
                .map_err(|_| format!("colour {s:?} has a non-hex digit"))
        };
        Ok(Rgb(channel(0)?, channel(2)?, channel(4)?))
    }

    /// `0xRRGGBB`.
    pub fn to_u32(self) -> u32 {
        (u32::from(self.0) << 16) | (u32::from(self.1) << 8) | u32::from(self.2)
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Rgb;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a colour string like \"#RRGGBB\"")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Rgb, E> {
                Rgb::from_hex(v).map_err(E::custom)
            }
        }
        d.deserialize_str(V)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskbarAlign {
    Left,
    Center,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchMode {
    Hidden,
    Icon,
    Box,
    /// Search icon with a text label.
    #[serde(rename = "icon-label")]
    IconLabel,
}

/// Drawing style of generated cursors.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorStyle {
    /// Straight edges, mitred corners.
    Classic,
    /// Soft corners.
    Rounded,
    /// Drawn on a 16x16 grid and scaled up without smoothing.
    Pixel,
}

/// What a preset does with the mouse cursors.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CursorSpec {
    /// Veneer does not decide: the cursors the user had before Veneer.
    #[default]
    Keep,
    /// The stock "Windows Default" scheme.
    WindowsDefault,
    /// Cursors drawn by Veneer.
    Generated {
        style: CursorStyle,
        fill: Rgb,
        outline: Rgb,
        /// Colour of badges (help, working) and small details.
        accent: Rgb,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SystemLook {
    pub apps_mode: ThemeMode,
    pub system_mode: ThemeMode,
    pub accent: Rgb,
    /// Accent colour on Start and the taskbar.
    pub accent_on_taskbar: bool,
    pub accent_on_title_bars: bool,
    pub transparency: bool,
    pub animations: bool,
    pub taskbar_align: TaskbarAlign,
    pub taskbar_autohide: bool,
    pub search: SearchMode,
    pub show_task_view: bool,
    pub show_widgets: bool,
    pub wallpaper: WallpaperSpec,
    #[serde(default)]
    pub cursor: CursorSpec,
}

/// Fine-tuning sliders. Always pass through [`Tweaks::clamped`] before use.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Tweaks {
    /// 0..=32 px
    pub corner_radius: f32,
    /// 0..=1
    pub shadow: f32,
    /// 0..=1
    pub blur: f32,
    /// 0.3..=1
    pub opacity: f32,
    /// 0..=1
    pub glow: f32,
}

impl Tweaks {
    pub const RADIUS_RANGE: (f32, f32) = (0.0, 32.0);
    pub const OPACITY_RANGE: (f32, f32) = (0.3, 1.0);

    pub fn clamped(self) -> Tweaks {
        let fix = |v: f32, (lo, hi): (f32, f32)| if v.is_nan() { lo } else { v.clamp(lo, hi) };
        Tweaks {
            corner_radius: fix(self.corner_radius, Self::RADIUS_RANGE),
            shadow: fix(self.shadow, (0.0, 1.0)),
            blur: fix(self.blur, (0.0, 1.0)),
            opacity: fix(self.opacity, Self::OPACITY_RANGE),
            glow: fix(self.glow, (0.0, 1.0)),
        }
    }

    pub fn in_range(&self) -> bool {
        *self == self.clamped()
    }
}

impl Default for Tweaks {
    fn default() -> Self {
        Tweaks {
            corner_radius: 8.0,
            shadow: 0.3,
            blur: 0.4,
            opacity: 0.85,
            glow: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WidgetKind {
    Clock,
    Calendar,
    SystemStats,
    NowPlaying,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BarEdge {
    Bottom,
    Top,
    Left,
    Right,
}

impl BarEdge {
    pub fn is_vertical(self) -> bool {
        matches!(self, BarEdge::Left | BarEdge::Right)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BarAlign {
    Start,
    Center,
    End,
}

/// Position and size of the taskbar / Veneer Bar. M0 stores it and draws it in previews only.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct BarSpec {
    pub edge: BarEdge,
    /// px, 28..=96
    pub thickness: f32,
    /// Fraction of the edge, 0.2..=1.0
    pub length: f32,
    /// Detached from the screen edge by `margin`.
    pub floating: bool,
    /// px, 0..=24
    pub margin: f32,
    pub align: BarAlign,
    /// px, 16..=48
    pub icon_size: f32,
    /// Use the self-drawn Veneer Bar instead of the real taskbar (needed for left/right).
    pub use_veneer_bar: bool,
}

impl BarSpec {
    pub const THICKNESS_RANGE: (f32, f32) = (28.0, 96.0);
    pub const LENGTH_RANGE: (f32, f32) = (0.2, 1.0);
    pub const MARGIN_RANGE: (f32, f32) = (0.0, 24.0);
    pub const ICON_RANGE: (f32, f32) = (16.0, 48.0);

    pub fn clamped(self) -> BarSpec {
        let fix = |v: f32, (lo, hi): (f32, f32), fallback: f32| {
            if v.is_nan() {
                fallback
            } else {
                v.clamp(lo, hi)
            }
        };
        let d = BarSpec::default();
        BarSpec {
            thickness: fix(self.thickness, Self::THICKNESS_RANGE, d.thickness),
            length: fix(self.length, Self::LENGTH_RANGE, d.length),
            margin: fix(self.margin, Self::MARGIN_RANGE, d.margin),
            icon_size: fix(self.icon_size, Self::ICON_RANGE, d.icon_size),
            ..self
        }
    }

    pub fn in_range(&self) -> bool {
        *self == self.clamped()
    }
}

impl Default for BarSpec {
    fn default() -> Self {
        BarSpec {
            edge: BarEdge::Bottom,
            thickness: 48.0,
            length: 1.0,
            floating: false,
            margin: 0.0,
            align: BarAlign::Center,
            icon_size: 24.0,
            use_veneer_bar: false,
        }
    }
}

/// Self-drawn shell parts. Stored and used for the preview only in M0.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ShellSpec {
    pub widgets: Vec<WidgetKind>,
    #[serde(default)]
    pub bar: BarSpec,
}

impl ShellSpec {
    /// Shell of a stock Windows install: no widgets, the real bottom taskbar.
    pub fn windows_default() -> ShellSpec {
        ShellSpec::default()
    }
}

/// Corner rounding of other apps' windows (`DWMWA_WINDOW_CORNER_PREFERENCE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CornerStyle {
    /// Veneer leaves the corners alone.
    #[default]
    Default,
    Square,
    Small,
    Round,
}

/// Border colour of other apps' windows (`DWMWA_BORDER_COLOR`).
///
/// Serialized as a plain string for the unit variants (`"accent"`) and as `{ color = "#RRGGBB" }`
/// for a custom colour, which reads well in a preset file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BorderStyle {
    #[default]
    Default,
    /// No border at all.
    None,
    /// The preset's accent colour.
    Accent,
    Color(Rgb),
}

/// Title bar colour of other apps' windows (`DWMWA_CAPTION_COLOR`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionStyle {
    #[default]
    Default,
    /// The preset's accent colour.
    Accent,
    Color(Rgb),
}

/// Material behind the title bar of other apps' windows (`DWMWA_SYSTEMBACKDROP_TYPE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backdrop {
    #[default]
    Default,
    None,
    Mica,
    Acrylic,
    Tabbed,
}

/// How Veneer restyles other apps' windows while the agent runs. The all-default value means
/// "touch no window".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct WindowStyle {
    pub corners: CornerStyle,
    pub border: BorderStyle,
    pub caption: CaptionStyle,
    pub backdrop: Backdrop,
    /// Force the dark title bar (`DWMWA_USE_IMMERSIVE_DARK_MODE`).
    pub dark_title: bool,
}

impl WindowStyle {
    /// True when Veneer would change nothing.
    pub fn is_default(&self) -> bool {
        *self == WindowStyle::default()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub tagline: String,
    pub look: SystemLook,
    pub tweaks: Tweaks,
    pub shell: ShellSpec,
    /// Other apps' windows; absent in older files and packs, meaning "leave them alone".
    #[serde(default)]
    pub windows: WindowStyle,
}

impl SystemLook {
    /// Factory look of a fresh Windows 11 install.
    pub fn windows_default() -> SystemLook {
        SystemLook {
            apps_mode: ThemeMode::Light,
            system_mode: ThemeMode::Light,
            accent: Rgb(0x00, 0x78, 0xD4),
            accent_on_taskbar: false,
            accent_on_title_bars: false,
            transparency: true,
            animations: true,
            taskbar_align: TaskbarAlign::Center,
            taskbar_autohide: false,
            search: SearchMode::Box,
            show_task_view: true,
            show_widgets: true,
            wallpaper: WallpaperSpec::File {
                path: r"C:\Windows\Web\Wallpaper\Windows\img0.jpg".to_string(),
            },
            cursor: CursorSpec::WindowsDefault,
        }
    }
}
