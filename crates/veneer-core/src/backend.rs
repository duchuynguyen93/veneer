//! The platform seam: `Backend` reads and changes the real system; `MockBackend` keeps the
//! "system" in memory for the UI and for tests.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::accent::{accent_palette, palette_bytes, to_abgr};
use crate::error::BackendError;
use crate::model::{SearchMode, SystemLook, TaskbarAlign, ThemeMode};
use crate::snapshot::{
    Captured, SettingKey, SettingValue, Snapshot, WallpaperKind, WallpaperOriginal,
};

/// Why something was skipped or failed. `key` is a locale key the UI translates; `detail` is
/// raw text (an OS error, say) shown as is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reason {
    pub key: &'static str,
    pub detail: Option<String>,
}

impl Reason {
    pub const WALLPAPER_MISSING: &'static str = "reason.wallpaper_missing";
    pub const NOTHING_TO_RESTORE: &'static str = "reason.nothing_to_restore";
    pub const ERROR: &'static str = "reason.error";
    /// The value could not be read when the snapshot was taken, so it is left as is.
    pub const UNREADABLE: &'static str = "reason.unreadable";
    pub const WALLPAPER_ABSENT: &'static str = "reason.wallpaper_absent";

    pub fn new(key: &'static str) -> Self {
        Reason { key, detail: None }
    }

    /// A generic failure carrying the untranslated error text.
    pub fn error(detail: impl Into<String>) -> Self {
        Reason {
            key: Self::ERROR,
            detail: Some(detail.into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Skipped(Reason),
    Failed(Reason),
}

/// What an apply/restore step was about; the UI maps each to a `report.<kind>` locale key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ApplyItemKind {
    ThemeMode,
    AccentColor,
    AccentSurfaces,
    Transparency,
    Animations,
    TaskbarAlign,
    AutoHide,
    Search,
    TaskView,
    Widgets,
    Wallpaper,
    Snapshot,
    Restore,
    RestartExplorer,
    Operation,
}

impl ApplyItemKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::ThemeMode => "report.theme_mode",
            Self::AccentColor => "report.accent_color",
            Self::AccentSurfaces => "report.accent_surfaces",
            Self::Transparency => "report.transparency",
            Self::Animations => "report.animations",
            Self::TaskbarAlign => "report.taskbar_align",
            Self::AutoHide => "report.auto_hide",
            Self::Search => "report.search",
            Self::TaskView => "report.task_view",
            Self::Widgets => "report.widgets",
            Self::Wallpaper => "report.wallpaper",
            Self::Snapshot => "report.snapshot",
            Self::Restore => "report.restore",
            Self::RestartExplorer => "report.restart_explorer",
            Self::Operation => "report.operation",
        }
    }

    pub const ALL: [ApplyItemKind; 15] = [
        Self::ThemeMode,
        Self::AccentColor,
        Self::AccentSurfaces,
        Self::Transparency,
        Self::Animations,
        Self::TaskbarAlign,
        Self::AutoHide,
        Self::Search,
        Self::TaskView,
        Self::Widgets,
        Self::Wallpaper,
        Self::Snapshot,
        Self::Restore,
        Self::RestartExplorer,
        Self::Operation,
    ];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyItem {
    pub item: ApplyItemKind,
    pub outcome: Outcome,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub items: Vec<ApplyItem>,
    pub needs_explorer_restart: bool,
}

impl ApplyReport {
    pub fn has_failures(&self) -> bool {
        self.items
            .iter()
            .any(|i| matches!(i.outcome, Outcome::Failed(_)))
    }
}

/// The registry-level values a look writes, in the order they are written.
pub fn look_values(look: &SystemLook) -> Vec<(SettingKey, SettingValue)> {
    use SettingKey as K;
    use SettingValue::{Binary, Bool, Dword, Str};
    let palette = accent_palette(look.accent);
    let flag = |b: bool| Dword(u32::from(b));
    vec![
        (K::AppsLight, flag(look.apps_mode == ThemeMode::Light)),
        (K::SystemLight, flag(look.system_mode == ThemeMode::Light)),
        (K::EnableTransparency, flag(look.transparency)),
        (K::ColorPrevalenceTaskbar, flag(look.accent_on_taskbar)),
        (K::ColorPrevalenceTitleBars, flag(look.accent_on_title_bars)),
        (K::DwmAccentColor, Dword(to_abgr(look.accent, 0xFF))),
        (K::DwmColorizationColor, Dword(to_abgr(look.accent, 0xC4))),
        (K::AccentPalette, Binary(palette_bytes(&palette).to_vec())),
        (K::AccentColorMenu, Dword(to_abgr(look.accent, 0xFF))),
        (K::StartColorMenu, Dword(to_abgr(palette[1], 0xFF))),
        // Windows would otherwise recolour the accent from the wallpaper.
        (K::AutoColorization, Str("0".to_string())),
        (
            K::TaskbarAl,
            Dword(match look.taskbar_align {
                TaskbarAlign::Left => 0,
                TaskbarAlign::Center => 1,
            }),
        ),
        (K::ShowTaskView, flag(look.show_task_view)),
        (K::TaskbarDa, flag(look.show_widgets)),
        (
            K::SearchMode,
            Dword(match look.search {
                SearchMode::Hidden => 0,
                SearchMode::Icon => 1,
                SearchMode::Box => 2,
            }),
        ),
        (K::TaskbarAutohide, Bool(look.taskbar_autohide)),
        (K::ClientAreaAnimation, Bool(look.animations)),
        (K::MinAnimate, Bool(look.animations)),
    ]
}

fn merge(a: Outcome, b: Outcome) -> Outcome {
    fn rank(o: &Outcome) -> u8 {
        match o {
            Outcome::Ok => 0,
            Outcome::Skipped(_) => 1,
            Outcome::Failed(_) => 2,
        }
    }
    if rank(&b) > rank(&a) { b } else { a }
}

/// Collapses per-key outcomes into one report line per kind, worst outcome winning.
pub fn build_report(
    outcomes: impl IntoIterator<Item = (ApplyItemKind, Outcome)>,
    needs_explorer_restart: bool,
) -> ApplyReport {
    let mut by_kind: BTreeMap<ApplyItemKind, Outcome> = BTreeMap::new();
    for (kind, outcome) in outcomes {
        let merged = match by_kind.remove(&kind) {
            Some(prev) => merge(prev, outcome),
            None => outcome,
        };
        by_kind.insert(kind, merged);
    }
    ApplyReport {
        items: by_kind
            .into_iter()
            .map(|(item, outcome)| ApplyItem { item, outcome })
            .collect(),
        needs_explorer_restart,
    }
}

pub trait Backend: Send {
    fn name(&self) -> &'static str;
    /// Reads one setting. A failed read is `Unreadable`, never `Absent`.
    fn read(&self, key: SettingKey) -> Captured<SettingValue>;
    fn read_wallpaper(&self) -> Captured<WallpaperOriginal>;
    /// Writes one setting; `None` deletes it. The restore primitive.
    fn write(&mut self, key: SettingKey, value: Option<&SettingValue>) -> Result<(), BackendError>;
    /// Puts the wallpaper back as described by `original`.
    fn restore_wallpaper(&mut self, original: &WallpaperOriginal) -> Outcome;
    /// Keys `apply` will write for this look; the engine captures their originals first.
    fn keys_for(&self, look: &SystemLook) -> Vec<SettingKey> {
        look_values(look).into_iter().map(|(k, _)| k).collect()
    }
    /// `wallpaper` is the image file to set (a generated PNG at the screen's resolution, or an
    /// existing file); `None` keeps the current wallpaper and is reported as `Skipped`.
    /// Every apply also writes `AutoColorization = "0"` so Windows does not override the accent.
    fn apply(&mut self, look: &SystemLook, wallpaper: Option<&Path>) -> ApplyReport;
    fn screen_size(&self) -> (u32, u32);
    fn restart_explorer(&mut self) -> Result<(), BackendError>;

    /// Restores every captured entry: `Absent` deletes, `Value` writes back, `Unreadable` is
    /// skipped and reported. One failed entry does not stop the others.
    fn restore(&mut self, snap: &Snapshot) -> ApplyReport {
        let mut outcomes = Vec::new();
        let mut restart = false;
        for (key, captured) in &snap.settings {
            let before = self.read(*key);
            let outcome = match captured {
                Captured::Absent => self.write(*key, None).into(),
                Captured::Value(v) => self.write(*key, Some(v)).into(),
                Captured::Unreadable(why) => Outcome::Skipped(Reason {
                    key: Reason::UNREADABLE,
                    detail: Some(why.clone()),
                }),
            };
            if key.needs_explorer_restart() && before != self.read(*key) {
                restart = true;
            }
            outcomes.push((key.item_kind(), outcome));
        }
        match &snap.wallpaper {
            None => {}
            Some(Captured::Value(w)) => {
                outcomes.push((ApplyItemKind::Wallpaper, self.restore_wallpaper(w)));
            }
            Some(Captured::Absent) => outcomes.push((
                ApplyItemKind::Wallpaper,
                Outcome::Skipped(Reason::new(Reason::WALLPAPER_ABSENT)),
            )),
            Some(Captured::Unreadable(why)) => outcomes.push((
                ApplyItemKind::Wallpaper,
                Outcome::Skipped(Reason {
                    key: Reason::UNREADABLE,
                    detail: Some(why.clone()),
                }),
            )),
        }
        if outcomes.is_empty() {
            outcomes.push((ApplyItemKind::Restore, Outcome::Ok));
        }
        build_report(outcomes, restart)
    }
}

impl From<Result<(), BackendError>> for Outcome {
    fn from(r: Result<(), BackendError>) -> Self {
        match r {
            Ok(()) => Outcome::Ok,
            Err(e) => Outcome::Failed(Reason::error(e.to_string())),
        }
    }
}

/// Everything the mock "system" holds.
#[derive(Clone, Debug, PartialEq)]
pub struct MockState {
    pub settings: BTreeMap<SettingKey, Captured<SettingValue>>,
    pub wallpaper: Captured<WallpaperOriginal>,
}

/// In-memory stand-in for a Windows machine, used until the real backend lands.
pub struct MockBackend {
    state: MockState,
    screen: (u32, u32),
    /// Keys whose writes fail, for tests.
    failing: BTreeSet<SettingKey>,
}

impl MockBackend {
    /// A fresh default Windows 11 install: light, accent #0078D4, taskbar centred, no wallpaper
    /// recorded.
    pub fn new() -> Self {
        let settings = look_values(&SystemLook::windows_default())
            .into_iter()
            .map(|(k, v)| (k, Captured::Value(v)))
            .collect();
        Self::with_state(MockState {
            settings,
            wallpaper: Captured::Absent,
        })
    }

    pub fn with_state(state: MockState) -> Self {
        MockBackend {
            state,
            screen: (2560, 1440),
            failing: BTreeSet::new(),
        }
    }

    pub fn state(&self) -> &MockState {
        &self.state
    }

    pub fn set_wallpaper_file(&mut self, path: &Path) {
        self.state.wallpaper = Captured::Value(WallpaperOriginal {
            kind: WallpaperKind::Picture {
                path: path.display().to_string(),
                backup_copy: None,
            },
            per_monitor: Vec::new(),
        });
    }

    pub fn set_setting(&mut self, key: SettingKey, value: Captured<SettingValue>) {
        // A missing entry already reads as `Absent`; keep one representation for it.
        match value {
            Captured::Absent => self.state.settings.remove(&key),
            v => self.state.settings.insert(key, v),
        };
    }

    /// Makes writes to `key` fail from now on.
    pub fn fail_writes(&mut self, key: SettingKey) {
        self.failing.insert(key);
    }

    pub fn heal_writes(&mut self) {
        self.failing.clear();
    }
}

impl Default for MockBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend for MockBackend {
    fn name(&self) -> &'static str {
        "Mock"
    }

    fn read(&self, key: SettingKey) -> Captured<SettingValue> {
        self.state
            .settings
            .get(&key)
            .cloned()
            .unwrap_or(Captured::Absent)
    }

    fn read_wallpaper(&self) -> Captured<WallpaperOriginal> {
        self.state.wallpaper.clone()
    }

    fn write(&mut self, key: SettingKey, value: Option<&SettingValue>) -> Result<(), BackendError> {
        if self.failing.contains(&key) {
            return Err(BackendError::Write(format!("{key:?}: access denied")));
        }
        match value {
            Some(v) => self.state.settings.insert(key, Captured::Value(v.clone())),
            None => self.state.settings.remove(&key),
        };
        Ok(())
    }

    fn restore_wallpaper(&mut self, original: &WallpaperOriginal) -> Outcome {
        let mut restored = original.clone();
        if let WallpaperKind::Picture { path, backup_copy } = &mut restored.kind {
            // Prefer the original file; fall back to our copy if it has gone.
            if !Path::new(path.as_str()).is_file()
                && let Some(copy) = backup_copy.as_ref()
            {
                *path = copy.clone();
            }
            *backup_copy = None;
        }
        self.state.wallpaper = Captured::Value(restored);
        Outcome::Ok
    }

    fn apply(&mut self, look: &SystemLook, wallpaper: Option<&Path>) -> ApplyReport {
        let mut restart = false;
        let mut outcomes = Vec::new();
        for (key, value) in look_values(look) {
            let before = self.read(key);
            let outcome = self.write(key, Some(&value)).into();
            if key.needs_explorer_restart() && before != self.read(key) {
                restart = true;
            }
            outcomes.push((key.item_kind(), outcome));
        }
        outcomes.push((
            ApplyItemKind::Wallpaper,
            match wallpaper {
                Some(p) => {
                    self.set_wallpaper_file(p);
                    Outcome::Ok
                }
                None => Outcome::Skipped(Reason::new(Reason::WALLPAPER_MISSING)),
            },
        ));
        build_report(outcomes, restart)
    }

    fn screen_size(&self) -> (u32, u32) {
        self.screen
    }

    fn restart_explorer(&mut self) -> Result<(), BackendError> {
        Ok(())
    }
}
