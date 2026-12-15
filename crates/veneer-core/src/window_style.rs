//! Pure logic of the window-style agent: which DWM attribute values a [`WindowStyle`] means, and
//! which windows the agent may touch. The Win32 calls live in `veneer-win`; everything decidable
//! without Windows is here so it can be tested anywhere.

use serde::{Deserialize, Serialize};

use crate::accent::contrast_ratio;
use crate::model::{Backdrop, BorderStyle, CaptionStyle, CornerStyle, Rgb, WindowStyle};

pub const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
pub const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
pub const DWMWA_BORDER_COLOR: u32 = 34;
pub const DWMWA_CAPTION_COLOR: u32 = 35;
pub const DWMWA_TEXT_COLOR: u32 = 36;
pub const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;

/// `DWMWA_COLOR_NONE`: draw no border.
pub const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
/// `DWMWA_COLOR_DEFAULT`: the system's own colour.
pub const DWMWA_COLOR_DEFAULT: u32 = 0xFFFF_FFFF;

/// `DWMWCP_*`.
const CORNER_DEFAULT: u32 = 0;
const CORNER_DO_NOT_ROUND: u32 = 1;
const CORNER_ROUND: u32 = 2;
const CORNER_ROUND_SMALL: u32 = 3;

/// `DWMSBT_*`.
const BACKDROP_AUTO: u32 = 0;
const BACKDROP_NONE: u32 = 1;
const BACKDROP_MICA: u32 = 2;
const BACKDROP_ACRYLIC: u32 = 3;
const BACKDROP_TABBED: u32 = 4;

/// `WS_CAPTION` (`WS_BORDER | WS_DLGFRAME`): a real title bar.
pub const WS_CAPTION: u32 = 0x00C0_0000;
/// `WS_CHILD`.
pub const WS_CHILD: u32 = 0x4000_0000;
/// `WS_EX_TOOLWINDOW`.
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;

/// Window classes of the shell and system surfaces, which are never restyled. `Progman` and
/// `WorkerW` hold the desktop, the `Shell_*TrayWnd` pair the taskbars; the other two are the
/// XAML hosts behind Start, Search and the flyouts. `ApplicationFrameWindow` (the frame of
/// Store apps such as Settings) is deliberately not listed: it is an ordinary captioned window
/// and DWM styles it like any other.
pub const SHELL_CLASSES: [&str; 6] = [
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Progman",
    "WorkerW",
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
];

/// Veneer's own executable name; never restyled (its own window draws its own chrome).
pub const OWN_EXE: &str = "veneer.exe";

/// Everything the agent needs, as written by the app to `window-style.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowStyleConfig {
    pub enabled: bool,
    pub style: WindowStyle,
    /// What `Accent` border and caption mean.
    pub accent: Rgb,
    /// Executable names (file name only) the agent leaves alone.
    pub exclude: Vec<String>,
}

impl Default for WindowStyleConfig {
    fn default() -> Self {
        WindowStyleConfig {
            enabled: false,
            style: WindowStyle::default(),
            accent: Rgb(0x00, 0x78, 0xD4),
            exclude: Vec::new(),
        }
    }
}

/// The DWM attribute values of one style; `None` means "do not set this attribute".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DwmValues {
    pub corner: Option<u32>,
    pub border: Option<u32>,
    pub caption: Option<u32>,
    pub text: Option<u32>,
    pub backdrop: Option<u32>,
    pub dark_mode: Option<u32>,
}

/// `COLORREF` is `0x00BBGGRR`, the reverse of the `0xRRGGBB` used elsewhere.
pub fn colorref(c: Rgb) -> u32 {
    u32::from(c.0) | (u32::from(c.1) << 8) | (u32::from(c.2) << 16)
}

/// White or black, whichever reads better on `background`.
pub fn text_color_for(background: Rgb) -> Rgb {
    let white = Rgb(0xFF, 0xFF, 0xFF);
    let black = Rgb(0, 0, 0);
    if contrast_ratio(white, background) >= contrast_ratio(black, background) {
        white
    } else {
        black
    }
}

/// The attribute values for `style`; `accent` stands in for `Accent` choices.
pub fn resolve(style: &WindowStyle, accent: Rgb) -> DwmValues {
    let caption_color = match style.caption {
        CaptionStyle::Default => None,
        CaptionStyle::Accent => Some(accent),
        CaptionStyle::Color(c) => Some(c),
    };
    DwmValues {
        corner: match style.corners {
            CornerStyle::Default => None,
            CornerStyle::Square => Some(CORNER_DO_NOT_ROUND),
            CornerStyle::Small => Some(CORNER_ROUND_SMALL),
            CornerStyle::Round => Some(CORNER_ROUND),
        },
        border: match style.border {
            BorderStyle::Default => None,
            BorderStyle::None => Some(DWMWA_COLOR_NONE),
            BorderStyle::Accent => Some(colorref(accent)),
            BorderStyle::Color(c) => Some(colorref(c)),
        },
        caption: caption_color.map(colorref),
        text: caption_color.map(|c| colorref(text_color_for(c))),
        backdrop: match style.backdrop {
            Backdrop::Default => None,
            Backdrop::None => Some(BACKDROP_NONE),
            Backdrop::Mica => Some(BACKDROP_MICA),
            Backdrop::Acrylic => Some(BACKDROP_ACRYLIC),
            Backdrop::Tabbed => Some(BACKDROP_TABBED),
        },
        dark_mode: style.dark_title.then_some(1),
    }
}

impl DwmValues {
    /// The values that undo these: every attribute that is set goes back to the system default,
    /// attributes that were never set stay untouched.
    pub fn reset(&self) -> DwmValues {
        DwmValues {
            corner: self.corner.map(|_| CORNER_DEFAULT),
            border: self.border.map(|_| DWMWA_COLOR_DEFAULT),
            caption: self.caption.map(|_| DWMWA_COLOR_DEFAULT),
            text: self.text.map(|_| DWMWA_COLOR_DEFAULT),
            backdrop: self.backdrop.map(|_| BACKDROP_AUTO),
            dark_mode: self.dark_mode.map(|_| 0),
        }
    }

    /// `(DWMWA_* attribute, value)` for every attribute that is set.
    pub fn attributes(&self) -> Vec<(u32, u32)> {
        [
            (DWMWA_WINDOW_CORNER_PREFERENCE, self.corner),
            (DWMWA_BORDER_COLOR, self.border),
            (DWMWA_CAPTION_COLOR, self.caption),
            (DWMWA_TEXT_COLOR, self.text),
            (DWMWA_SYSTEMBACKDROP_TYPE, self.backdrop),
            (DWMWA_USE_IMMERSIVE_DARK_MODE, self.dark_mode),
        ]
        .into_iter()
        .filter_map(|(attr, v)| Some((attr, v?)))
        .collect()
    }

    pub fn is_empty(&self) -> bool {
        *self == DwmValues::default()
    }
}

/// What one window carried before the agent first touched it: only the attributes Windows lets
/// us read back (`DwmGetWindowAttribute` refuses the colours). `None` means "could not read".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Prior {
    pub dark: Option<u32>,
    pub corner: Option<u32>,
    pub backdrop: Option<u32>,
}

/// What to write to a window to go from carrying `applied` (what the agent set on it so far;
/// empty for a window it has not touched) to `wanted`, given its `prior`:
/// - an attribute in `wanted` is set to that value;
/// - an attribute in `applied` but not in `wanted` goes back to the prior value (the system
///   default when the prior could not be read; always the default for the colours);
/// - anything else is left alone.
///
/// A full reset is `values_for(prior, applied, &DwmValues::default())`.
pub fn values_for(prior: &Prior, applied: &DwmValues, wanted: &DwmValues) -> DwmValues {
    fn pick(wanted: Option<u32>, applied: Option<u32>, back: u32) -> Option<u32> {
        wanted.or_else(|| applied.map(|_| back))
    }
    DwmValues {
        corner: pick(
            wanted.corner,
            applied.corner,
            prior.corner.unwrap_or(CORNER_DEFAULT),
        ),
        border: pick(wanted.border, applied.border, DWMWA_COLOR_DEFAULT),
        caption: pick(wanted.caption, applied.caption, DWMWA_COLOR_DEFAULT),
        text: pick(wanted.text, applied.text, DWMWA_COLOR_DEFAULT),
        backdrop: pick(
            wanted.backdrop,
            applied.backdrop,
            prior.backdrop.unwrap_or(BACKDROP_AUTO),
        ),
        dark_mode: pick(wanted.dark_mode, applied.dark_mode, prior.dark.unwrap_or(0)),
    }
}

/// The cheap part of [`should_style`], decidable from the style bits alone: a real title bar,
/// not a child, not a tool window. The hook runs this before it asks Windows about the process.
pub fn may_have_title_bar(style: u32, ex_style: u32) -> bool {
    style & WS_CAPTION == WS_CAPTION && style & WS_CHILD == 0 && ex_style & WS_EX_TOOLWINDOW == 0
}

/// What the agent learned about one window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowInfo {
    pub class: String,
    /// File name of the owning executable; empty when it could not be read.
    pub exe_name: String,
    /// `GWL_STYLE`.
    pub style: u32,
    /// `GWL_EXSTYLE`.
    pub ex_style: u32,
    pub visible: bool,
    /// Parented to the desktop (not a child window).
    pub is_top_level: bool,
    /// The window rectangle covers its whole monitor (a game or video in full screen).
    pub covers_monitor: bool,
    /// Belongs to the agent's own process.
    pub own_process: bool,
}

/// The file name of `path` (either separator), lower-cased.
pub fn exe_key(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .trim()
        .to_lowercase()
}

/// Whether the agent may restyle this window. `exclude` holds executable names.
pub fn should_style(info: &WindowInfo, exclude: &[String]) -> bool {
    if !info.visible || !info.is_top_level || info.own_process || info.covers_monitor {
        return false;
    }
    if !may_have_title_bar(info.style, info.ex_style) {
        return false;
    }
    if SHELL_CLASSES.contains(&info.class.as_str()) {
        return false;
    }
    let exe = exe_key(&info.exe_name);
    if exe.is_empty() {
        // Unknown owner (access denied): the other rules decided.
        return true;
    }
    exe != OWN_EXE && !exclude.iter().any(|e| exe_key(e) == exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normal() -> WindowInfo {
        WindowInfo {
            class: "Notepad".into(),
            exe_name: "notepad.exe".into(),
            style: WS_CAPTION | 0x0001_0000,
            ex_style: 0,
            visible: true,
            is_top_level: true,
            covers_monitor: false,
            own_process: false,
        }
    }

    #[test]
    fn colorref_is_bgr() {
        assert_eq!(colorref(Rgb(0x11, 0x22, 0x33)), 0x0033_2211);
        assert_eq!(colorref(Rgb(0xFF, 0, 0)), 0x0000_00FF);
    }

    #[test]
    fn default_style_sets_nothing() {
        let v = resolve(&WindowStyle::default(), Rgb(1, 2, 3));
        assert!(v.is_empty());
        assert!(v.attributes().is_empty());
        assert!(v.reset().is_empty());
    }

    #[test]
    fn corners_map_to_dwmwcp() {
        let of = |corners| {
            resolve(
                &WindowStyle {
                    corners,
                    ..Default::default()
                },
                Rgb(0, 0, 0),
            )
            .corner
        };
        assert_eq!(of(CornerStyle::Default), None);
        assert_eq!(of(CornerStyle::Square), Some(1));
        assert_eq!(of(CornerStyle::Round), Some(2));
        assert_eq!(of(CornerStyle::Small), Some(3));
    }

    #[test]
    fn backdrops_map_to_dwmsbt() {
        let of = |backdrop| {
            resolve(
                &WindowStyle {
                    backdrop,
                    ..Default::default()
                },
                Rgb(0, 0, 0),
            )
            .backdrop
        };
        assert_eq!(of(Backdrop::Default), None);
        assert_eq!(of(Backdrop::None), Some(1));
        assert_eq!(of(Backdrop::Mica), Some(2));
        assert_eq!(of(Backdrop::Acrylic), Some(3));
        assert_eq!(of(Backdrop::Tabbed), Some(4));
    }

    #[test]
    fn border_choices() {
        let accent = Rgb(0x0A, 0x84, 0xFF);
        let of = |border| {
            resolve(
                &WindowStyle {
                    border,
                    ..Default::default()
                },
                accent,
            )
            .border
        };
        assert_eq!(of(BorderStyle::Default), None);
        assert_eq!(of(BorderStyle::None), Some(0xFFFF_FFFE));
        assert_eq!(of(BorderStyle::Accent), Some(0x00FF_840A));
        assert_eq!(of(BorderStyle::Color(Rgb(0, 0, 0x80))), Some(0x0080_0000));
    }

    #[test]
    fn caption_sets_colour_and_readable_text() {
        let of = |caption| {
            resolve(
                &WindowStyle {
                    caption,
                    ..Default::default()
                },
                Rgb(0xFF, 0xE0, 0x00),
            )
        };
        assert_eq!(of(CaptionStyle::Default).caption, None);
        assert_eq!(of(CaptionStyle::Default).text, None);
        // Navy: white text.
        let navy = of(CaptionStyle::Color(Rgb(0, 0, 0x80)));
        assert_eq!(navy.caption, Some(0x0080_0000));
        assert_eq!(navy.text, Some(0x00FF_FFFF));
        // Yellow accent: black text.
        let yellow = of(CaptionStyle::Accent);
        assert_eq!(yellow.caption, Some(colorref(Rgb(0xFF, 0xE0, 0x00))));
        assert_eq!(yellow.text, Some(0));
    }

    #[test]
    fn text_colour_follows_contrast() {
        assert_eq!(text_color_for(Rgb(0, 0, 0)), Rgb(255, 255, 255));
        assert_eq!(text_color_for(Rgb(255, 255, 255)), Rgb(0, 0, 0));
        assert_eq!(text_color_for(Rgb(0x2E, 0x34, 0x40)), Rgb(255, 255, 255));
        assert_eq!(text_color_for(Rgb(0xE0, 0xE0, 0xE0)), Rgb(0, 0, 0));
    }

    #[test]
    fn dark_title_sets_dark_mode_only_when_asked() {
        let on = resolve(
            &WindowStyle {
                dark_title: true,
                ..Default::default()
            },
            Rgb(0, 0, 0),
        );
        assert_eq!(on.dark_mode, Some(1));
        assert_eq!(on.reset().dark_mode, Some(0));
        assert_eq!(on.attributes(), vec![(DWMWA_USE_IMMERSIVE_DARK_MODE, 1)]);
    }

    #[test]
    fn reset_undoes_only_what_was_set() {
        let v = resolve(
            &WindowStyle {
                corners: CornerStyle::Round,
                border: BorderStyle::None,
                caption: CaptionStyle::Accent,
                backdrop: Backdrop::Mica,
                dark_title: true,
            },
            Rgb(1, 2, 3),
        );
        let r = v.reset();
        assert_eq!(r.corner, Some(0));
        assert_eq!(r.border, Some(DWMWA_COLOR_DEFAULT));
        assert_eq!(r.caption, Some(DWMWA_COLOR_DEFAULT));
        assert_eq!(r.text, Some(DWMWA_COLOR_DEFAULT));
        assert_eq!(r.backdrop, Some(0));
        assert_eq!(r.dark_mode, Some(0));
        let only_corner = resolve(
            &WindowStyle {
                corners: CornerStyle::Square,
                ..Default::default()
            },
            Rgb(1, 2, 3),
        )
        .reset();
        assert_eq!(
            only_corner,
            DwmValues {
                corner: Some(0),
                ..Default::default()
            }
        );
        assert_eq!(v.attributes().len(), 6);
    }

    fn dark_on() -> DwmValues {
        resolve(
            &WindowStyle {
                dark_title: true,
                ..Default::default()
            },
            Rgb(0, 0, 0),
        )
    }

    #[test]
    fn first_styling_writes_exactly_the_wanted_values() {
        let wanted = resolve(
            &WindowStyle {
                corners: CornerStyle::Round,
                dark_title: true,
                ..Default::default()
            },
            Rgb(1, 2, 3),
        );
        let prior = Prior {
            dark: Some(1),
            corner: Some(3),
            backdrop: Some(2),
        };
        assert_eq!(values_for(&prior, &DwmValues::default(), &wanted), wanted);
    }

    #[test]
    fn dropping_an_attribute_restores_the_prior_not_the_default() {
        let applied = dark_on();
        let prior = Prior {
            dark: Some(1),
            ..Default::default()
        };
        let back = values_for(&prior, &applied, &DwmValues::default());
        assert_eq!(back.dark_mode, Some(1));
        assert_eq!(back.corner, None);
        // Prior not readable: the default, as before.
        let unknown = values_for(&Prior::default(), &applied, &DwmValues::default());
        assert_eq!(unknown.dark_mode, Some(0));
    }

    #[test]
    fn restore_uses_prior_for_readable_attributes_and_default_for_colours() {
        let applied = resolve(
            &WindowStyle {
                corners: CornerStyle::Round,
                border: BorderStyle::None,
                caption: CaptionStyle::Accent,
                backdrop: Backdrop::Mica,
                dark_title: true,
            },
            Rgb(1, 2, 3),
        );
        let prior = Prior {
            dark: Some(1),
            corner: Some(3),
            backdrop: Some(4),
        };
        let r = values_for(&prior, &applied, &DwmValues::default());
        assert_eq!(r.corner, Some(3));
        assert_eq!(r.backdrop, Some(4));
        assert_eq!(r.dark_mode, Some(1));
        assert_eq!(r.border, Some(DWMWA_COLOR_DEFAULT));
        assert_eq!(r.caption, Some(DWMWA_COLOR_DEFAULT));
        assert_eq!(r.text, Some(DWMWA_COLOR_DEFAULT));
        // With a default prior this is exactly `DwmValues::reset`.
        assert_eq!(
            values_for(&Prior::default(), &applied, &DwmValues::default()),
            applied.reset()
        );
    }

    #[test]
    fn changing_style_overrides_and_returns_only_what_was_dropped() {
        let applied = resolve(
            &WindowStyle {
                corners: CornerStyle::Round,
                dark_title: true,
                ..Default::default()
            },
            Rgb(0, 0, 0),
        );
        let wanted = resolve(
            &WindowStyle {
                corners: CornerStyle::Square,
                backdrop: Backdrop::Mica,
                ..Default::default()
            },
            Rgb(0, 0, 0),
        );
        let prior = Prior {
            dark: Some(1),
            corner: Some(0),
            backdrop: Some(0),
        };
        let w = values_for(&prior, &applied, &wanted);
        assert_eq!(w.corner, Some(1));
        assert_eq!(w.backdrop, Some(2));
        assert_eq!(w.dark_mode, Some(1));
        assert_eq!(w.border, None);
    }

    #[test]
    fn nothing_applied_and_nothing_wanted_writes_nothing() {
        let prior = Prior {
            dark: Some(1),
            corner: Some(2),
            backdrop: Some(3),
        };
        assert!(values_for(&prior, &DwmValues::default(), &DwmValues::default()).is_empty());
    }

    #[test]
    fn title_bar_prefilter_never_admits_what_should_style_refuses() {
        for style in [
            0,
            WS_CAPTION,
            WS_CAPTION | WS_CHILD,
            0x0080_0000,
            WS_CAPTION | 0x0001_0000,
        ] {
            for ex_style in [0, WS_EX_TOOLWINDOW] {
                let info = WindowInfo {
                    style,
                    ex_style,
                    ..normal()
                };
                if !may_have_title_bar(style, ex_style) {
                    assert!(!should_style(&info, &[]), "{style:#x} {ex_style:#x}");
                }
            }
        }
        assert!(may_have_title_bar(WS_CAPTION | 0x0001_0000, 0));
        assert!(!may_have_title_bar(WS_CAPTION | WS_CHILD, 0));
        assert!(!may_have_title_bar(WS_CAPTION, WS_EX_TOOLWINDOW));
    }

    #[test]
    fn ordinary_window_is_styled() {
        assert!(should_style(&normal(), &[]));
    }

    #[test]
    fn each_rule_can_veto() {
        let no = |f: &dyn Fn(&mut WindowInfo)| {
            let mut w = normal();
            f(&mut w);
            assert!(!should_style(&w, &[]));
        };
        no(&|w| w.visible = false);
        no(&|w| w.is_top_level = false);
        no(&|w| w.own_process = true);
        no(&|w| w.covers_monitor = true);
        no(&|w| w.style = 0);
        // Only half of WS_CAPTION (a thin border, no title bar).
        no(&|w| w.style = 0x0080_0000);
        no(&|w| w.ex_style = WS_EX_TOOLWINDOW);
        no(&|w| w.exe_name = "veneer.exe".into());
        no(&|w| w.exe_name = r"C:\Program Files\Veneer\VENEER.EXE".into());
    }

    #[test]
    fn shell_classes_are_never_styled() {
        for class in SHELL_CLASSES {
            let mut w = normal();
            w.class = class.into();
            assert!(!should_style(&w, &[]), "{class}");
        }
        let mut frame = normal();
        frame.class = "ApplicationFrameWindow".into();
        assert!(should_style(&frame, &[]));
    }

    #[test]
    fn exclusions_compare_file_names_ignoring_case() {
        let w = normal();
        assert!(!should_style(&w, &["NOTEPAD.EXE".to_string()]));
        assert!(!should_style(
            &w,
            &[r"C:\Windows\System32\notepad.exe".to_string()]
        ));
        assert!(should_style(&w, &["calc.exe".to_string()]));
        assert!(should_style(&w, &["pad.exe".to_string()]));
    }

    #[test]
    fn unknown_owner_is_styled_when_the_rest_passes() {
        let mut w = normal();
        w.exe_name = String::new();
        assert!(should_style(&w, &["notepad.exe".to_string()]));
    }

    #[test]
    fn config_json_round_trips_and_tolerates_missing_fields() {
        let cfg = WindowStyleConfig {
            enabled: true,
            style: WindowStyle {
                corners: CornerStyle::Round,
                border: BorderStyle::Color(Rgb(1, 2, 3)),
                caption: CaptionStyle::Accent,
                backdrop: Backdrop::Tabbed,
                dark_title: true,
            },
            accent: Rgb(9, 8, 7),
            exclude: vec!["a.exe".into()],
        };
        let json = serde_json::to_string(&cfg).unwrap();
        assert_eq!(
            serde_json::from_str::<WindowStyleConfig>(&json).unwrap(),
            cfg
        );
        let empty: WindowStyleConfig = serde_json::from_str("{}").unwrap();
        assert!(!empty.enabled && empty.style.is_default() && empty.exclude.is_empty());
        let partial: WindowStyleConfig =
            serde_json::from_str(r#"{"enabled":true,"style":{"corners":"round"}}"#).unwrap();
        assert!(partial.enabled);
        assert_eq!(partial.style.corners, CornerStyle::Round);
    }
}
