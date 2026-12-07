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

/// A group of settings the user can ask Veneer to leave alone ("Keep mine").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockCategory {
    Wallpaper,
    /// Mode + accent + accent surfaces.
    Colors,
    /// Alignment, auto-hide, Search, Task view, Widgets.
    Taskbar,
    /// Transparency + animations.
    Effects,
}

impl LockCategory {
    pub const ALL: [LockCategory; 4] =
        [Self::Wallpaper, Self::Colors, Self::Taskbar, Self::Effects];
}

impl SettingKey {
    /// Which "Keep mine" switch covers this key.
    pub fn category(self) -> LockCategory {
        match self {
            Self::AppsLight
            | Self::SystemLight
            | Self::ColorPrevalenceTaskbar
            | Self::ColorPrevalenceTitleBars
            | Self::DwmAccentColor
            | Self::DwmColorizationColor
            | Self::AccentPalette
            | Self::AccentColorMenu
            | Self::StartColorMenu
            | Self::AutoColorization => LockCategory::Colors,
            Self::EnableTransparency | Self::ClientAreaAnimation | Self::MinAnimate => {
                LockCategory::Effects
            }
            Self::TaskbarAl
            | Self::ShowTaskView
            | Self::TaskbarDa
            | Self::SearchMode
            | Self::TaskbarAutohide => LockCategory::Taskbar,
        }
    }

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

    /// Whether Explorer has to restart before a change to this key shows. `false` for every key
    /// until `veneer-probe live` on a real PC says otherwise; the function stays so the answer
    /// can be set per key without touching callers.
    pub fn needs_explorer_restart(self) -> bool {
        false
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum SettingValue {
    Dword(u32),
    Str(String),
    Binary(Vec<u8>),
    Bool(bool),
    /// Write-only: "this number, in whatever type the value already has" (a string for
    /// `REG_SZ`, a DWORD for `REG_DWORD`, a DWORD when absent). The real backend picks the type;
    /// the mock treats it as `Dword`. Reads never return it.
    Auto(u32),
}

impl SettingValue {
    /// `Auto(n)` as the `Dword(n)` the mock stores; every other value unchanged.
    pub fn normalized(self) -> SettingValue {
        match self {
            SettingValue::Auto(n) => SettingValue::Dword(n),
            v => v,
        }
    }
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
    /// Our copy of each `per_monitor` file (same index), made when the snapshot was taken.
    #[serde(default)]
    pub per_monitor_backup: Vec<Option<String>>,
    /// `DESKTOP_WALLPAPER_POSITION` (fill, fit, ...) at capture time.
    #[serde(default)]
    pub position: Option<u32>,
}

/// Where one restored wallpaper goes: a monitor (`None` = all) and the file to use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreTarget {
    pub monitor: Option<String>,
    /// `None`: neither the original nor our copy exists any more.
    pub path: Option<String>,
}

impl WallpaperOriginal {
    /// What to set for a `Picture` original: the original file if it still exists, else our
    /// copy. Empty for the other kinds.
    pub fn restore_targets(&self) -> Vec<RestoreTarget> {
        let WallpaperKind::Picture { path, backup_copy } = &self.kind else {
            return Vec::new();
        };
        let pick = |orig: &str, copy: Option<&String>| {
            if std::path::Path::new(orig).is_file() {
                Some(orig.to_string())
            } else {
                copy.filter(|c| std::path::Path::new(c.as_str()).is_file())
                    .cloned()
            }
        };
        if self.per_monitor.is_empty() {
            return vec![RestoreTarget {
                monitor: None,
                path: pick(path, backup_copy.as_ref()),
            }];
        }
        self.per_monitor
            .iter()
            .enumerate()
            .map(|(i, (id, orig))| RestoreTarget {
                monitor: Some(id.clone()),
                path: pick(
                    orig,
                    self.per_monitor_backup.get(i).and_then(Option::as_ref),
                ),
            })
            .collect()
    }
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
