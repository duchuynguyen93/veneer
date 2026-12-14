//! On-disk state: the original-system snapshot, user settings and generated wallpapers.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::model::{
    Backdrop, BarAlign, BarEdge, BorderStyle, CaptionStyle, CornerStyle, CursorSpec, Preset, Rgb,
    SearchMode, TaskbarAlign, ThemeMode,
};
use crate::snapshot::{LockCategory, SCHEMA_VERSION, Snapshot};
use crate::window_style::WindowStyleConfig;

const SNAPSHOT_FILE: &str = "original-snapshot.json";
const SETTINGS_FILE: &str = "settings.json";
const WINDOW_STYLE_FILE: &str = "window-style.json";

/// Current `settings.json` layout version.
pub const SETTINGS_VERSION: u32 = 1;

/// What the user chose and changed, persisted between runs. Every field has a default, so older
/// or newer files with missing or unknown fields still load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    /// UI language code ("en" / "vi"); `None` until the user picks one.
    pub language: Option<String>,
    pub selected: Option<String>,
    /// Only what differs from the built-in preset, by preset id.
    pub presets: HashMap<String, PresetOverride>,
    /// "Keep mine": categories every preset leaves alone.
    pub locked: BTreeSet<LockCategory>,
    /// Replace a slideshow or Windows Spotlight background too (default: leave it alone).
    pub replace_slideshow: bool,
    /// Author name offered when exporting a theme.
    pub author: String,
    /// Executables whose windows the agent never restyles (file names).
    pub window_exclude: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: SETTINGS_VERSION,
            language: None,
            selected: None,
            presets: HashMap::new(),
            locked: BTreeSet::new(),
            replace_slideshow: false,
            author: String::new(),
            window_exclude: Vec::new(),
        }
    }
}

macro_rules! overrides {
    ($(#[$m:meta])* $name:ident { $($f:ident : $t:ty => $($path:ident).+),* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct $name {
            $( #[serde(skip_serializing_if = "Option::is_none")] pub $f: Option<$t>, )*
        }

        impl $name {
            /// Writes the set fields onto `p`.
            pub fn apply(&self, p: &mut Preset) {
                $( if let Some(v) = &self.$f { p.$($path).+ = v.clone(); } )*
            }

            /// The fields where `edited` differs from `base`.
            pub fn diff(base: &Preset, edited: &Preset) -> Self {
                $name {
                    $( $f: (base.$($path).+ != edited.$($path).+).then(|| edited.$($path).+.clone()), )*
                }
            }

            pub fn is_empty(&self) -> bool {
                *self == Self::default()
            }
        }
    };
}

overrides! {
    /// User changes to one preset, stored as a diff: fields left `None` follow the built-in
    /// preset, so presets can evolve without invalidating saved settings.
    PresetOverride {
        corner_radius: f32 => tweaks.corner_radius,
        shadow: f32 => tweaks.shadow,
        blur: f32 => tweaks.blur,
        opacity: f32 => tweaks.opacity,
        glow: f32 => tweaks.glow,
        apps_mode: ThemeMode => look.apps_mode,
        system_mode: ThemeMode => look.system_mode,
        accent: Rgb => look.accent,
        accent_on_taskbar: bool => look.accent_on_taskbar,
        accent_on_title_bars: bool => look.accent_on_title_bars,
        transparency: bool => look.transparency,
        animations: bool => look.animations,
        taskbar_align: TaskbarAlign => look.taskbar_align,
        taskbar_autohide: bool => look.taskbar_autohide,
        search: SearchMode => look.search,
        show_task_view: bool => look.show_task_view,
        show_widgets: bool => look.show_widgets,
        bar_edge: BarEdge => shell.bar.edge,
        bar_thickness: f32 => shell.bar.thickness,
        bar_length: f32 => shell.bar.length,
        bar_floating: bool => shell.bar.floating,
        bar_margin: f32 => shell.bar.margin,
        bar_align: BarAlign => shell.bar.align,
        bar_icon_size: f32 => shell.bar.icon_size,
        bar_use_veneer_bar: bool => shell.bar.use_veneer_bar,
        cursor: CursorSpec => look.cursor,
        window_corners: CornerStyle => windows.corners,
        window_border: BorderStyle => windows.border,
        window_caption: CaptionStyle => windows.caption,
        window_backdrop: Backdrop => windows.backdrop,
        window_dark_title: bool => windows.dark_title,
    }
}

impl PresetOverride {
    /// `base` with this override applied and the numeric ranges enforced.
    pub fn resolve(&self, base: &Preset) -> Preset {
        let mut p = base.clone();
        self.apply(&mut p);
        p.tweaks = p.tweaks.clamped();
        p.shell.bar = p.shell.bar.clamped();
        p.look.wallpaper = p.look.wallpaper.clamped();
        p
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    /// Snapshot, settings and backups (`%APPDATA%\veneer` on Windows).
    pub dir: PathBuf,
    /// Generated wallpapers and the log (`%LOCALAPPDATA%\veneer` on Windows): machine-local
    /// files that must not roam.
    cache: PathBuf,
}

/// Writes through a temp file and renames, so a crash never leaves a half-written file.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

impl Store {
    /// One directory for everything (`VENEER_DATA_DIR`, tests).
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        Store {
            cache: dir.clone(),
            dir,
        }
    }

    /// Separate config and cache directories.
    pub fn with_dirs(dir: impl Into<PathBuf>, cache: impl Into<PathBuf>) -> Self {
        Store {
            dir: dir.into(),
            cache: cache.into(),
        }
    }

    /// The per-user locations: `<config dir>/veneer` and `<local data dir>/veneer`
    /// (`%APPDATA%` and `%LOCALAPPDATA%` on Windows).
    pub fn standard() -> Self {
        let sub = |base: Option<PathBuf>| base.unwrap_or_else(std::env::temp_dir).join("veneer");
        Store::with_dirs(sub(dirs::config_dir()), sub(dirs::data_local_dir()))
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.cache.clone()
    }

    /// Where generated wallpapers live.
    pub fn wallpapers_dir(&self) -> PathBuf {
        self.cache.join("wallpapers")
    }

    /// Where generated cursor files live, one folder per look.
    pub fn cursors_dir(&self) -> PathBuf {
        self.cache.join("cursors")
    }

    /// Where imported `.veneer` themes live, one folder each.
    pub fn themes_dir(&self) -> PathBuf {
        self.cache.join("themes")
    }

    fn restored_path(&self) -> PathBuf {
        self.cache.join("restored-wallpaper.txt")
    }

    /// Wallpaper paths (ours) that a finished Restore or Reset left in place because there was
    /// no original wallpaper to put back. They must not be mistaken for a lost snapshot.
    pub fn leftover_wallpapers(&self) -> Vec<String> {
        fs::read_to_string(self.restored_path())
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    pub fn set_leftover_wallpapers(&self, paths: &[String]) {
        let _ = if paths.is_empty() {
            fs::remove_file(self.restored_path())
        } else {
            write_atomic(&self.restored_path(), paths.join("\n").as_bytes())
                .map_err(|_| std::io::Error::other("cannot write the leftover wallpaper list"))
        };
    }

    /// What the agent reads (see `WindowStyleConfig`). Machine-local, so in the cache folder.
    pub fn window_style_path(&self) -> PathBuf {
        self.cache.join(WINDOW_STYLE_FILE)
    }

    /// `None` when the file is missing or unreadable (the agent then styles nothing).
    pub fn load_window_style(&self) -> Option<WindowStyleConfig> {
        serde_json::from_slice(&fs::read(self.window_style_path()).ok()?).ok()
    }

    pub fn save_window_style(&self, cfg: &WindowStyleConfig) -> Result<(), CoreError> {
        write_atomic(&self.window_style_path(), &serde_json::to_vec_pretty(cfg)?)
    }

    pub fn log_path(&self) -> PathBuf {
        self.cache.join("veneer.log")
    }

    fn snapshot_path(&self) -> PathBuf {
        self.dir.join(SNAPSHOT_FILE)
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.dir.join("backup")
    }

    pub fn original_snapshot(&self) -> Result<Option<Snapshot>, CoreError> {
        match fs::read(self.snapshot_path()) {
            Ok(bytes) => {
                let snap: Snapshot = serde_json::from_slice(&bytes)?;
                if snap.schema_version > SCHEMA_VERSION {
                    return Err(CoreError::UnsupportedSnapshot(snap.schema_version));
                }
                Ok(Some(snap))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Persists the snapshot. The engine only ever adds entries to it (capture-on-first-write),
    /// so an entry once written is never replaced.
    pub fn save_snapshot(&self, snap: &Snapshot) -> Result<(), CoreError> {
        write_atomic(&self.snapshot_path(), &serde_json::to_vec_pretty(snap)?)
    }

    pub fn snapshot_exists(&self) -> bool {
        self.snapshot_path().exists()
    }

    pub fn clear_original_snapshot(&self) -> Result<(), CoreError> {
        match fs::remove_file(self.snapshot_path()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// A missing file gives defaults. A file that does not parse is moved to
    /// `settings.json.bak` and defaults are used, so a bad file never blocks the app.
    pub fn load_settings(&self) -> Result<Settings, CoreError> {
        let path = self.dir.join(SETTINGS_FILE);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(e) => return Err(e.into()),
        };
        match serde_json::from_slice(&bytes) {
            Ok(s) => Ok(s),
            Err(_) => {
                let mut bak = path.as_os_str().to_owned();
                bak.push(".bak");
                fs::rename(&path, PathBuf::from(bak))?;
                Ok(Settings::default())
            }
        }
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<(), CoreError> {
        write_atomic(
            &self.dir.join(SETTINGS_FILE),
            &serde_json::to_vec_pretty(settings)?,
        )
    }
}
