//! `WinBackend`: `veneer_core::Backend` over the real registry, shell and desktop wallpaper.

use std::collections::BTreeSet;
use std::path::PathBuf;

use veneer_core::{
    ApplyItemKind, ApplyReport, Backend, BackendError, Capabilities, Captured, MonitorInfo,
    Outcome, Reason, SettingKey, SettingValue, Store, SystemLook, WallpaperKind, WallpaperOriginal,
    WallpaperPlan, WindowStyleConfig, build_report, look_values,
};

use crate::reg::{self, ACCESS_DENIED, Loc, describe};
use crate::shell;
use crate::wallpaper::{ComGuard, Desktop};

/// `DWPOS_FILL`.
const POSITION_FILL: u32 = 4;

pub struct WinBackend {
    // Drop order: the COM objects go before COM is uninitialised.
    desktop: Result<Desktop, String>,
    _com: ComGuard,
    caps: Option<Capabilities>,
    /// `caps` plus the keys a test write found protected.
    apply_caps: Option<Capabilities>,
    /// Where the window-style config for the agent is written; without it window styling is
    /// reported as skipped.
    store: Option<Store>,
}

impl WinBackend {
    /// Initialises COM (STA) on the calling thread, so create and use the backend on one
    /// thread (`BackendWorker` does).
    pub fn new() -> Self {
        let com = ComGuard::new();
        let desktop = Desktop::new().map_err(|e| describe(&e));
        WinBackend {
            desktop,
            _com: com,
            caps: None,
            apply_caps: None,
            store: None,
        }
    }

    /// Like [`WinBackend::new`], with the folder the agent's config goes to.
    pub fn with_store(store: Store) -> Self {
        WinBackend {
            store: Some(store),
            ..Self::new()
        }
    }

    fn desktop(&self) -> Result<&Desktop, String> {
        self.desktop.as_ref().map_err(Clone::clone)
    }

    fn set_wallpaper(&self, plan: &WallpaperPlan) -> Outcome {
        let desktop = match self.desktop() {
            Ok(d) => d,
            Err(e) => return Outcome::Failed(Reason::error(e)),
        };
        let fail = |e: windows::core::Error| Outcome::Failed(Reason::error(describe(&e)));
        match plan {
            WallpaperPlan::Keep(reason) => Outcome::Skipped(reason.clone()),
            WallpaperPlan::Same(path) => {
                if let Err(e) = desktop.set_position(POSITION_FILL) {
                    return fail(e);
                }
                match desktop.set_wallpaper(None, &path.display().to_string()) {
                    Ok(()) => Outcome::Ok,
                    Err(e) => fail(e),
                }
            }
            WallpaperPlan::PerMonitor(list) => {
                if let Err(e) = desktop.set_position(POSITION_FILL) {
                    return fail(e);
                }
                let mut outcome = Outcome::Ok;
                for (id, path) in list {
                    if let Err(e) = desktop.set_wallpaper(Some(id), &path.display().to_string()) {
                        outcome = fail(e);
                    }
                }
                outcome
            }
        }
    }

    /// Keys whose parent Windows refuses to open for writing (policy, UCPD). Only opens keys;
    /// nothing is written, so this is safe to run when the app starts.
    fn probe_protected(&self) -> BTreeSet<SettingKey> {
        let mut protected = BTreeSet::new();
        for key in ALL_KEYS {
            if let Loc::Reg(path, _) = reg::loc(key)
                && let Err(e) = reg::probe_open_for_write(path)
                && reg::code(&e) == ACCESS_DENIED
            {
                protected.insert(key);
            }
        }
        protected
    }
}

impl Default for WinBackend {
    fn default() -> Self {
        Self::new()
    }
}

pub const ALL_KEYS: [SettingKey; 37] = [
    SettingKey::AppsLight,
    SettingKey::SystemLight,
    SettingKey::EnableTransparency,
    SettingKey::ColorPrevalenceTaskbar,
    SettingKey::ColorPrevalenceTitleBars,
    SettingKey::DwmAccentColor,
    SettingKey::DwmColorizationColor,
    SettingKey::AccentPalette,
    SettingKey::AccentColorMenu,
    SettingKey::StartColorMenu,
    SettingKey::AutoColorization,
    SettingKey::TaskbarAl,
    SettingKey::ShowTaskView,
    SettingKey::TaskbarDa,
    SettingKey::SearchMode,
    SettingKey::TaskbarAutohide,
    SettingKey::ClientAreaAnimation,
    SettingKey::MinAnimate,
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

fn bool_of(value: Option<&SettingValue>) -> Result<bool, BackendError> {
    match value {
        Some(SettingValue::Bool(b)) => Ok(*b),
        Some(SettingValue::Dword(n)) | Some(SettingValue::Auto(n)) => Ok(*n != 0),
        // These settings have no "absent" state to restore to.
        _ => Err(BackendError::Write(
            "this setting only takes an on/off value".into(),
        )),
    }
}

impl Backend for WinBackend {
    fn name(&self) -> &'static str {
        "Windows"
    }

    fn read(&self, key: SettingKey) -> Captured<SettingValue> {
        match reg::loc(key) {
            Loc::Reg(path, name) => reg::read_hkcu(path, name),
            Loc::AppBarAutohide => shell::autohide(),
            Loc::ClientAreaAnimation => shell::client_area_animation(),
            Loc::MinAnimate => shell::min_animate(),
        }
    }

    fn write(&mut self, key: SettingKey, value: Option<&SettingValue>) -> Result<(), BackendError> {
        let spi = |r: Result<(), windows::core::Error>| {
            r.map_err(|e| BackendError::Write(format!("{key:?}: {}", describe(&e))))
        };
        match reg::loc(key) {
            Loc::Reg(path, name) => reg::write_hkcu(path, name, value),
            Loc::AppBarAutohide => spi(shell::set_autohide(bool_of(value)?)),
            Loc::ClientAreaAnimation => spi(shell::set_client_area_animation(bool_of(value)?)),
            Loc::MinAnimate => spi(shell::set_min_animate(bool_of(value)?)),
        }
    }

    fn read_wallpaper(&self) -> Captured<WallpaperOriginal> {
        let desktop = match self.desktop() {
            Ok(d) => d,
            Err(e) => return Captured::Unreadable(e),
        };
        let position = desktop.position().ok();
        let original = |kind, per_monitor, slideshow| {
            Captured::Value(WallpaperOriginal {
                kind,
                per_monitor,
                per_monitor_backup: Vec::new(),
                position,
                slideshow,
            })
        };
        match desktop.is_slideshow() {
            Ok(true) => {
                // Without the sources Restore can only tell the user to switch it back on.
                let slideshow = desktop
                    .slideshow()
                    .inspect_err(|e| log::warn!("cannot read the slideshow: {}", describe(e)))
                    .ok();
                return original(WallpaperKind::Slideshow, Vec::new(), slideshow);
            }
            Ok(false) => {}
            Err(e) => return Captured::Unreadable(describe(&e)),
        }
        // UNCERTAIN: Windows Spotlight on the desktop is detected from this flag alone.
        // `veneer-probe` dumps the key so the real condition can be confirmed.
        if reg::dword(&reg::read_hkcu(reg::SPOTLIGHT, "EnabledState")) == Some(1) {
            return original(WallpaperKind::Spotlight, Vec::new(), None);
        }
        let monitors = match desktop.monitors() {
            Ok(m) => m,
            Err(e) => return Captured::Unreadable(describe(&e)),
        };
        let mut per_monitor = Vec::new();
        for m in &monitors {
            match desktop.wallpaper(&m.id) {
                Ok(p) if !p.is_empty() => per_monitor.push((m.id.clone(), p)),
                Ok(_) => {}
                Err(e) => return Captured::Unreadable(describe(&e)),
            }
        }
        match per_monitor.first() {
            None => match desktop.background_color() {
                Ok(rgb) => original(WallpaperKind::SolidColor { rgb }, Vec::new(), None),
                Err(e) => Captured::Unreadable(describe(&e)),
            },
            Some((_, first)) => original(
                WallpaperKind::Picture {
                    path: first.clone(),
                    backup_copy: None,
                },
                per_monitor,
                None,
            ),
        }
    }

    fn restore_wallpaper(&mut self, original: &WallpaperOriginal) -> Outcome {
        let desktop = match self.desktop() {
            Ok(d) => d,
            Err(e) => return Outcome::Failed(Reason::error(e)),
        };
        let fail = |e: windows::core::Error| Outcome::Failed(Reason::error(describe(&e)));
        let outcome = match &original.kind {
            WallpaperKind::Picture { .. } => {
                let mut outcome = Outcome::Ok;
                for target in original.restore_targets() {
                    let Some(path) = target.path else {
                        outcome = Outcome::Skipped(Reason::new(Reason::WALLPAPER_MISSING));
                        continue;
                    };
                    if let Err(e) = desktop.set_wallpaper(target.monitor.as_deref(), &path) {
                        outcome = fail(e);
                    }
                }
                outcome
            }
            WallpaperKind::SolidColor { rgb } => {
                match desktop
                    .set_background_color(*rgb)
                    .and_then(|()| desktop.set_wallpaper(None, ""))
                {
                    Ok(()) => Outcome::Ok,
                    Err(e) => fail(e),
                }
            }
            WallpaperKind::Slideshow => match original.slideshow.as_ref() {
                Some(s) if !s.paths.is_empty() => match desktop.set_slideshow(s) {
                    Ok(()) => Outcome::Ok,
                    Err(e) => fail(e),
                },
                // A snapshot from before the sources were recorded.
                _ => return Outcome::Skipped(Reason::new(Reason::WALLPAPER_RESTORE_MANUAL)),
            },
            // Spotlight is switched on in Settings only.
            WallpaperKind::Spotlight | WallpaperKind::Unknown => {
                return Outcome::Skipped(Reason::new(Reason::WALLPAPER_RESTORE_MANUAL));
            }
        };
        if let Some(position) = original.position
            && let Err(e) = desktop.set_position(position)
            && outcome == Outcome::Ok
        {
            return fail(e);
        }
        outcome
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
        outcomes.push((ApplyItemKind::Wallpaper, self.set_wallpaper(wallpaper)));
        build_report(outcomes, restart)
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        let Ok(desktop) = self.desktop() else {
            return Vec::new();
        };
        desktop
            .monitors()
            .unwrap_or_default()
            .into_iter()
            .map(|m| MonitorInfo {
                primary: m.primary(),
                id: m.id,
                width: m.width,
                height: m.height,
            })
            .collect()
    }

    fn capabilities(&mut self) -> Capabilities {
        if let Some(c) = &self.caps {
            return c.clone();
        }
        let version = |name: &str| reg::read_hklm(reg::NT_VERSION, name);
        let build = reg::string(&version("CurrentBuild"))
            .or_else(|| reg::string(&version("CurrentBuildNumber")))
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        let caps = Capabilities {
            build,
            ubr: reg::dword(&version("UBR")).unwrap_or(0),
            display_version: reg::string(&version("DisplayVersion"))
                .or_else(|| reg::string(&version("ReleaseId")))
                .unwrap_or_default(),
            high_contrast: shell::high_contrast(),
            protected: self.probe_protected(),
        };
        self.caps = Some(caps.clone());
        caps
    }

    fn apply_capabilities(&mut self) -> Capabilities {
        if let Some(c) = &self.apply_caps {
            return c.clone();
        }
        let mut caps = self.capabilities();
        let defaults: std::collections::BTreeMap<_, _> =
            look_values(&SystemLook::windows_default())
                .into_iter()
                .collect();
        for key in ALL_KEYS {
            if caps.protected.contains(&key) {
                continue;
            }
            if let Loc::Reg(path, name) = reg::loc(key)
                && let Some(dummy) = defaults.get(&key)
                && let Err(e) = reg::probe_write(path, name, dummy)
                && reg::code(&e) == ACCESS_DENIED
            {
                caps.protected.insert(key);
            }
        }
        self.apply_caps = Some(caps.clone());
        caps
    }

    fn restart_explorer(&mut self) -> Result<(), BackendError> {
        shell::restart_explorer().map_err(BackendError::Explorer)
    }

    fn set_window_style(&mut self, cfg: Option<&WindowStyleConfig>) -> Outcome {
        let Some(store) = &self.store else {
            return Outcome::Skipped(Reason::error("no data folder"));
        };
        let off = WindowStyleConfig::default();
        let cfg = cfg.unwrap_or(&off);
        // Before it is overwritten: with no agent running, turning styling off needs to know
        // what the windows were styled with.
        let old = store.load_window_style();
        if let Err(e) = store.save_window_style(cfg) {
            return Outcome::Failed(Reason::error(e.to_string()));
        }
        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => return Outcome::Failed(Reason::error(e.to_string())),
        };
        match crate::agent::set_wanted(&exe, store, cfg.enabled, old.as_ref()) {
            Ok(()) => Outcome::Ok,
            Err(e) => Outcome::Failed(Reason::error(e)),
        }
    }

    fn notify_changed(&mut self) {
        shell::broadcast_setting_change();
    }

    fn notify_cursors_changed(&mut self) {
        // Failing only means the new cursors show after the next sign-in.
        if let Err(e) = shell::reload_cursors() {
            log::warn!("SPI_SETCURSORS failed: {}", describe(&e));
        }
    }

    fn wallpaper_fallback_source(&self) -> Option<PathBuf> {
        std::env::var_os("APPDATA")
            .map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Themes\TranscodedWallpaper"))
    }

    fn marker(&self) -> bool {
        reg::dword(&reg::read_hkcu(reg::VENEER, "Applied")) == Some(1)
    }

    fn set_marker(&mut self, on: bool) -> Result<(), BackendError> {
        reg::write_hkcu(
            reg::VENEER,
            "Applied",
            on.then_some(&SettingValue::Dword(1)),
        )
    }
}
