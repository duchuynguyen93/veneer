//! The platform seam: `Backend` reads and changes the real system; `MockBackend` keeps the
//! "system" in memory for the UI and for tests.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::accent::{accent_palette, palette_bytes, to_abgr, to_argb};
use crate::error::BackendError;
use crate::model::{SearchMode, SystemLook, TaskbarAlign, ThemeMode};
use crate::snapshot::{
    Captured, SettingKey, SettingValue, SlideshowOriginal, Snapshot, WallpaperKind,
    WallpaperOriginal,
};
use crate::window_style::WindowStyleConfig;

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
    /// The user keeps this category ("Keep mine").
    pub const LOCKED: &'static str = "reason.locked";
    /// Windows refuses writes to this value (policy or protection).
    pub const PROTECTED: &'static str = "reason.protected";
    /// The record of the original look is gone; nothing was captured.
    pub const SNAPSHOT_LOST: &'static str = "reason.snapshot_lost";
    /// The wallpaper is a slideshow or Spotlight and the user did not ask to replace it.
    pub const WALLPAPER_SLIDESHOW: &'static str = "reason.wallpaper_slideshow";
    /// The original wallpaper (Spotlight, or a slideshow whose sources were not recorded) cannot
    /// be put back by Veneer; the user switches it on again in Settings.
    pub const WALLPAPER_RESTORE_MANUAL: &'static str = "reason.wallpaper_restore_manual";
    /// Windows high contrast is on: it owns the cursors.
    pub const HIGH_CONTRAST: &'static str = "reason.high_contrast";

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
    Cursors,
    WindowStyle,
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
            Self::Cursors => "report.cursors",
            Self::WindowStyle => "report.window_style",
            Self::Snapshot => "report.snapshot",
            Self::Restore => "report.restore",
            Self::RestartExplorer => "report.restart_explorer",
            Self::Operation => "report.operation",
        }
    }

    pub const ALL: [ApplyItemKind; 17] = [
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
        Self::Cursors,
        Self::WindowStyle,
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

/// One display, in physical pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    /// Backend-specific identifier (a device path on Windows).
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

/// What `apply` does with the wallpaper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WallpaperPlan {
    /// Leave the wallpaper alone; reported as skipped with this reason.
    Keep(Reason),
    /// One file on every monitor.
    Same(PathBuf),
    /// `(monitor id, file)` for each monitor.
    PerMonitor(Vec<(String, PathBuf)>),
}

/// What this machine lets Veneer do. Probed once per backend.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub build: u32,
    pub ubr: u32,
    pub display_version: String,
    pub high_contrast: bool,
    /// Keys Windows refuses writes to (policy, UCPD...). Veneer skips them.
    pub protected: BTreeSet<SettingKey>,
}

impl Capabilities {
    /// Windows 11 starts at build 22000.
    pub fn supported(&self) -> bool {
        self.build >= 22000
    }
}

/// The registry-level values a look writes, in the order they are written.
///
/// Colour formats are the least certain part: `DwmColorizationColor` is `0xAARRGGBB`, the other
/// colours `0xAABBGGRR`, and `StartColorMenu` takes palette shade 4. All of that is from
/// community notes, so check it with `veneer-probe diff` after picking an accent in Settings.
pub fn look_values(look: &SystemLook) -> Vec<(SettingKey, SettingValue)> {
    use SettingKey as K;
    use SettingValue::{Auto, Binary, Bool, Dword};
    let palette = accent_palette(look.accent);
    let flag = |b: bool| Dword(u32::from(b));
    vec![
        (K::AppsLight, flag(look.apps_mode == ThemeMode::Light)),
        (K::SystemLight, flag(look.system_mode == ThemeMode::Light)),
        (K::EnableTransparency, flag(look.transparency)),
        (K::ColorPrevalenceTaskbar, flag(look.accent_on_taskbar)),
        (K::ColorPrevalenceTitleBars, flag(look.accent_on_title_bars)),
        (K::DwmAccentColor, Dword(to_abgr(look.accent, 0xFF))),
        // ARGB, unlike its neighbours. Verify with `veneer-probe diff`.
        (K::DwmColorizationColor, Dword(to_argb(look.accent, 0xC4))),
        (K::AccentPalette, Binary(palette_bytes(&palette).to_vec())),
        (K::AccentColorMenu, Dword(to_abgr(look.accent, 0xFF))),
        // Shade 4 of the palette. Verify with `veneer-probe diff`.
        (K::StartColorMenu, Dword(to_abgr(palette[4], 0xFF))),
        // Windows would otherwise recolour the accent from the wallpaper.
        (K::AutoColorization, Auto(0)),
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
                SearchMode::IconLabel => 3,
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

/// Not `Send`: a COM-backed implementation lives on one thread (see `BackendWorker`).
pub trait Backend {
    fn name(&self) -> &'static str;
    /// Reads one setting. A failed read is `Unreadable`, never `Absent`.
    fn read(&self, key: SettingKey) -> Captured<SettingValue>;
    fn read_wallpaper(&self) -> Captured<WallpaperOriginal>;
    /// Writes one setting; `None` deletes it. The restore primitive.
    fn write(&mut self, key: SettingKey, value: Option<&SettingValue>) -> Result<(), BackendError>;
    /// Puts the wallpaper back as described by `original`.
    fn restore_wallpaper(&mut self, original: &WallpaperOriginal) -> Outcome;
    /// Writes `look_values(look)` except the keys in `skip` (locked or protected, already
    /// reported by the engine), then applies the wallpaper plan.
    fn apply(
        &mut self,
        look: &SystemLook,
        skip: &BTreeSet<SettingKey>,
        wallpaper: &WallpaperPlan,
    ) -> ApplyReport;
    /// Connected displays; empty when unknown (the engine then renders 2560x1440).
    fn monitors(&self) -> Vec<MonitorInfo>;
    fn capabilities(&mut self) -> Capabilities;
    /// Like [`Backend::capabilities`], but may spend more effort finding protected keys (the
    /// real backend test-writes each value). Called when preparing an Apply, never on start-up.
    fn apply_capabilities(&mut self) -> Capabilities {
        self.capabilities()
    }
    fn restart_explorer(&mut self) -> Result<(), BackendError>;
    /// Hands the window-style settings to the background agent (and starts or stops it);
    /// `None` turns window styling off. Not part of the snapshot: the Windows default is "no
    /// attributes set", so turning it off is the whole restore.
    fn set_window_style(&mut self, cfg: Option<&WindowStyleConfig>) -> Outcome;
    /// Called after an apply or a restore: tell the running system its settings changed
    /// (a `WM_SETTINGCHANGE` broadcast on Windows).
    fn notify_changed(&mut self) {}
    /// Called once after cursor values were written or restored: make the system reload its
    /// cursors (`SPI_SETCURSORS` on Windows).
    fn notify_cursors_changed(&mut self) {}
    /// A file that still holds the current wallpaper's pixels when the wallpaper's own file is
    /// gone (`TranscodedWallpaper` on Windows). Only used to make the backup copy.
    fn wallpaper_fallback_source(&self) -> Option<PathBuf> {
        None
    }
    /// Whether Veneer has ever changed this machine (survives losing the snapshot file).
    fn marker(&self) -> bool;
    fn set_marker(&mut self, on: bool) -> Result<(), BackendError>;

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

/// In-memory stand-in for a Windows machine, used by the UI on non-Windows hosts and by tests.
pub struct MockBackend {
    state: MockState,
    monitors: Vec<MonitorInfo>,
    capabilities: Capabilities,
    marker: bool,
    window_style: Option<WindowStyleConfig>,
    /// Keys whose writes fail, for tests.
    failing: BTreeSet<SettingKey>,
}

impl MockBackend {
    /// A fresh default Windows 11 install: light, accent #0078D4, taskbar centred, the stock
    /// cursor scheme, no wallpaper recorded.
    pub fn new() -> Self {
        let settings = look_values(&SystemLook::windows_default())
            .into_iter()
            .map(|(k, v)| (k, Some(v)))
            .chain(crate::cursor::windows_default_values())
            .filter_map(|(k, v)| Some((k, Captured::Value(v?.normalized()))))
            .collect();
        Self::with_state(MockState {
            settings,
            wallpaper: Captured::Absent,
        })
    }

    pub fn with_state(state: MockState) -> Self {
        MockBackend {
            state,
            monitors: Vec::new(),
            capabilities: Capabilities {
                build: 26100,
                ubr: 0,
                display_version: "24H2".to_string(),
                high_contrast: false,
                protected: BTreeSet::new(),
            },
            marker: false,
            window_style: None,
            failing: BTreeSet::new(),
        }
    }

    pub fn state(&self) -> &MockState {
        &self.state
    }

    /// The last window-style config handed over (`None`: styling is off).
    pub fn window_style(&self) -> Option<&WindowStyleConfig> {
        self.window_style.as_ref()
    }

    pub fn set_wallpaper_file(&mut self, path: &Path) {
        self.state.wallpaper = Captured::Value(WallpaperOriginal {
            kind: WallpaperKind::Picture {
                path: path.display().to_string(),
                backup_copy: None,
            },
            per_monitor: Vec::new(),
            per_monitor_backup: Vec::new(),
            position: None,
            slideshow: None,
        });
    }

    /// Pretends the desktop is a slideshow drawing from `paths`.
    pub fn set_wallpaper_slideshow(&mut self, paths: &[&str]) {
        self.state.wallpaper = Captured::Value(WallpaperOriginal {
            kind: WallpaperKind::Slideshow,
            per_monitor: Vec::new(),
            per_monitor_backup: Vec::new(),
            position: None,
            slideshow: Some(SlideshowOriginal {
                paths: paths.iter().map(|p| (*p).to_string()).collect(),
                options: 0,
                tick_ms: 600_000,
            }),
        });
    }

    /// Pretends the desktop is a slideshow or Spotlight.
    pub fn set_wallpaper_kind(&mut self, kind: WallpaperKind) {
        self.state.wallpaper = Captured::Value(WallpaperOriginal {
            kind,
            per_monitor: Vec::new(),
            per_monitor_backup: Vec::new(),
            position: None,
            slideshow: None,
        });
    }

    pub fn set_setting(&mut self, key: SettingKey, value: Captured<SettingValue>) {
        // A missing entry already reads as `Absent`; keep one representation for it.
        match value {
            Captured::Absent => self.state.settings.remove(&key),
            v => self.state.settings.insert(key, v),
        };
    }

    pub fn set_monitors(&mut self, monitors: Vec<MonitorInfo>) {
        self.monitors = monitors;
    }

    pub fn set_capabilities(&mut self, capabilities: Capabilities) {
        self.capabilities = capabilities;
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
            Some(v) => self
                .state
                .settings
                .insert(key, Captured::Value(v.clone().normalized())),
            None => self.state.settings.remove(&key),
        };
        Ok(())
    }

    fn restore_wallpaper(&mut self, original: &WallpaperOriginal) -> Outcome {
        match &original.kind {
            WallpaperKind::Slideshow
                if original
                    .slideshow
                    .as_ref()
                    .is_some_and(|s| !s.paths.is_empty()) =>
            {
                self.state.wallpaper = Captured::Value(original.clone());
                return Outcome::Ok;
            }
            WallpaperKind::Slideshow | WallpaperKind::Spotlight | WallpaperKind::Unknown => {
                return Outcome::Skipped(Reason::new(Reason::WALLPAPER_RESTORE_MANUAL));
            }
            _ => {}
        }
        let mut restored = original.clone();
        if let WallpaperKind::Picture { path, backup_copy } = &mut restored.kind {
            // Prefer the original file; fall back to our copy if it has gone.
            if !Path::new(path.as_str()).is_file()
                && let Some(copy) = backup_copy.as_ref()
            {
                *path = copy.clone();
            }
            *backup_copy = None;
            for (i, (_, p)) in restored.per_monitor.iter_mut().enumerate() {
                if !Path::new(p.as_str()).is_file()
                    && let Some(Some(copy)) = original.per_monitor_backup.get(i)
                {
                    *p = copy.clone();
                }
            }
            restored.per_monitor_backup = Vec::new();
        }
        self.state.wallpaper = Captured::Value(restored);
        Outcome::Ok
    }

    fn apply(
        &mut self,
        look: &SystemLook,
        skip: &BTreeSet<SettingKey>,
        wallpaper: &WallpaperPlan,
    ) -> ApplyReport {
        let mut restart = false;
        let mut outcomes = Vec::new();
        for (key, value) in look_values(look) {
            if skip.contains(&key) {
                continue;
            }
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
                WallpaperPlan::Keep(reason) => Outcome::Skipped(reason.clone()),
                WallpaperPlan::Same(p) => {
                    self.set_wallpaper_file(p);
                    Outcome::Ok
                }
                WallpaperPlan::PerMonitor(list) => {
                    match list.first() {
                        Some((_, first)) => self.set_wallpaper_file(first),
                        None => return build_report(outcomes, restart),
                    }
                    if let Captured::Value(w) = &mut self.state.wallpaper {
                        w.per_monitor = list
                            .iter()
                            .map(|(id, p)| (id.clone(), p.display().to_string()))
                            .collect();
                    }
                    Outcome::Ok
                }
            },
        ));
        build_report(outcomes, restart)
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        self.monitors.clone()
    }

    fn capabilities(&mut self) -> Capabilities {
        self.capabilities.clone()
    }

    fn restart_explorer(&mut self) -> Result<(), BackendError> {
        Ok(())
    }

    fn set_window_style(&mut self, cfg: Option<&WindowStyleConfig>) -> Outcome {
        self.window_style = cfg.cloned();
        Outcome::Ok
    }

    fn marker(&self) -> bool {
        self.marker
    }

    fn set_marker(&mut self, on: bool) -> Result<(), BackendError> {
        self.marker = on;
        Ok(())
    }
}
