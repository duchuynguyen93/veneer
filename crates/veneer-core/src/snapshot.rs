//! The original-system snapshot. It is written once and then only ever *extended*: every setting
//! is captured the first time Veneer is about to write it, and an entry that exists is never
//! replaced, so Restore always returns to the state from before Veneer touched that setting.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::backend::ApplyItemKind;
use crate::model::Rgb;

pub const SCHEMA_VERSION: u32 = 1;

/// What reading a value gave. A failed read is `Unreadable`, never `Absent`: restoring must not
/// delete a value we merely failed to read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", content = "value", rename_all = "snake_case")]
pub enum Captured<T> {
    /// The value does not exist; restoring deletes it.
    Absent,
    Value(T),
    /// The read failed (reason). Restoring skips it and reports it as skipped.
    Unreadable(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingKey {
    AppsLight,
    SystemLight,
    EnableTransparency,
    ColorPrevalenceTaskbar,
    ColorPrevalenceTitleBars,
    DwmAccentColor,
    DwmColorizationColor,
    AccentPalette,
    AccentColorMenu,
    StartColorMenu,
    AutoColorization,
    TaskbarAl,
    ShowTaskView,
    TaskbarDa,
    SearchMode,
    TaskbarAutohide,
    ClientAreaAnimation,
    MinAnimate,
}

impl SettingKey {
    /// The report line this key belongs to.
    pub fn item_kind(self) -> ApplyItemKind {
        use ApplyItemKind as K;
        match self {
            Self::AppsLight | Self::SystemLight => K::ThemeMode,
            Self::EnableTransparency => K::Transparency,
            Self::ColorPrevalenceTaskbar | Self::ColorPrevalenceTitleBars => K::AccentSurfaces,
            Self::DwmAccentColor
            | Self::DwmColorizationColor
            | Self::AccentPalette
            | Self::AccentColorMenu
            | Self::StartColorMenu
            | Self::AutoColorization => K::AccentColor,
            Self::TaskbarAl => K::TaskbarAlign,
            Self::ShowTaskView => K::TaskView,
            Self::TaskbarDa => K::Widgets,
            Self::SearchMode => K::Search,
            Self::TaskbarAutohide => K::AutoHide,
            Self::ClientAreaAnimation | Self::MinAnimate => K::Animations,
        }
    }

    /// Whether Explorer has to restart before a change to this key shows.
    pub fn needs_explorer_restart(self) -> bool {
        matches!(
            self,
            Self::TaskbarAl
                | Self::ShowTaskView
                | Self::TaskbarDa
                | Self::SearchMode
                | Self::TaskbarAutohide
                | Self::ColorPrevalenceTaskbar
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum SettingValue {
    Dword(u32),
    Str(String),
    Binary(Vec<u8>),
    Bool(bool),
}

/// What the desktop background was. Slideshow and Spotlight are modelled so M1 can restore
/// them best-effort and report it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WallpaperKind {
    Picture {
        path: String,
        /// Our copy of the file, made when the snapshot was taken.
        backup_copy: Option<String>,
    },
    SolidColor {
        rgb: Rgb,
    },
    Slideshow,
    Spotlight,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WallpaperOriginal {
    pub kind: WallpaperKind,
    /// `(monitor id, picture path)` for per-monitor wallpapers.
    pub per_monitor: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub schema_version: u32,
    pub created_unix: u64,
    pub settings: BTreeMap<SettingKey, Captured<SettingValue>>,
    /// `None` until the wallpaper is first about to be written.
    pub wallpaper: Option<Captured<WallpaperOriginal>>,
}

impl Snapshot {
    pub fn new(created_unix: u64) -> Self {
        Snapshot {
            schema_version: SCHEMA_VERSION,
            created_unix,
            settings: BTreeMap::new(),
            wallpaper: None,
        }
    }
}
