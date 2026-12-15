//! "What will change": a read-only dry run of an apply. It reads the system through the backend
//! and the store, and writes nothing (no wallpaper is rendered, no snapshot is taken).

use super::*;
use crate::model::CursorStyle;
use crate::store::Settings;

/// One thing an apply would change. `from` and `to` are language-neutral tokens (`on`, `off`,
/// `light`, `dark`, `left`, `center`, `hidden`, `icon`, `box`, `icon_label`, `unset`,
/// `unknown`, `#RRGGBB`, and per-kind words such as `generated`); the UI turns them into text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedChange {
    pub kind: ApplyItemKind,
    /// The setting for registry-backed items; `None` for wallpaper, cursors and window style.
    pub key: Option<SettingKey>,
    pub from: String,
    pub to: String,
}

/// The keys worth a line of their own. The other keys of a kind (accent palette, menu colours,
/// the second animation switch) follow these, so listing them would only repeat a line.
const LISTED: [SettingKey; 12] = [
    SettingKey::AppsLight,
    SettingKey::SystemLight,
    SettingKey::EnableTransparency,
    SettingKey::ColorPrevalenceTaskbar,
    SettingKey::ColorPrevalenceTitleBars,
    SettingKey::DwmAccentColor,
    SettingKey::TaskbarAl,
    SettingKey::ShowTaskView,
    SettingKey::TaskbarDa,
    SettingKey::SearchMode,
    SettingKey::TaskbarAutohide,
    SettingKey::ClientAreaAnimation,
];

fn flag(on: bool) -> String {
    (if on { "on" } else { "off" }).to_string()
}

/// The token of a registry value, by what the key means.
fn token(key: SettingKey, value: &Captured<SettingValue>) -> String {
    let n = match value {
        Captured::Absent => return "unset".into(),
        Captured::Unreadable(_) => return "unknown".into(),
        Captured::Value(SettingValue::Dword(n) | SettingValue::Auto(n)) => *n,
        Captured::Value(SettingValue::Bool(b)) => return flag(*b),
        Captured::Value(_) => return "unknown".into(),
    };
    match key {
        SettingKey::AppsLight | SettingKey::SystemLight => {
            (if n == 0 { "dark" } else { "light" }).into()
        }
        SettingKey::TaskbarAl => (if n == 0 { "left" } else { "center" }).into(),
        SettingKey::SearchMode => match n {
            0 => "hidden",
            1 => "icon",
            2 => "box",
            _ => "icon_label",
        }
        .into(),
        // `0xAABBGGRR`
        SettingKey::DwmAccentColor => {
            format!(
                "#{:02X}{:02X}{:02X}",
                n & 0xFF,
                (n >> 8) & 0xFF,
                (n >> 16) & 0xFF
            )
        }
        _ => flag(n != 0),
    }
}

fn current_wallpaper_paths(backend: &dyn Backend) -> Option<Vec<String>> {
    let Captured::Value(w) = backend.read_wallpaper() else {
        return None;
    };
    if !w.per_monitor.is_empty() {
        return Some(w.per_monitor.into_iter().map(|(_, p)| p).collect());
    }
    match w.kind {
        WallpaperKind::Picture { path, .. } => Some(vec![path]),
        _ => None,
    }
}

fn normalized_paths(paths: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut v: Vec<String> = paths
        .into_iter()
        .map(|p| p.to_lowercase().replace('\\', "/"))
        .collect();
    v.sort();
    v.dedup();
    v
}

fn wallpaper_change(
    backend: &dyn Backend,
    store: &Store,
    preset: &Preset,
    settings: &Settings,
) -> Option<PlannedChange> {
    if settings.locked.contains(&LockCategory::Wallpaper) {
        return None;
    }
    if !settings.replace_slideshow
        && original_is_dynamic(backend, store.original_snapshot().ok()?.as_ref())
    {
        return None;
    }
    let (expected, to): (Vec<String>, &str) = match &preset.look.wallpaper {
        WallpaperSpec::File { path } => {
            if !Path::new(path).is_file() {
                return None;
            }
            (vec![path.clone()], "file")
        }
        spec => {
            let monitors = backend.monitors();
            let sizes: Vec<(u32, u32)> = if monitors.is_empty() {
                vec![FALLBACK_SIZE]
            } else {
                monitors
                    .iter()
                    .map(|m| (m.width.max(1), m.height.max(1)))
                    .collect()
            };
            let mut paths = Vec::new();
            for size in sizes {
                let name = generated_name(&preset.id, spec, size).ok()?;
                paths.push(store.wallpapers_dir().join(name).display().to_string());
            }
            (paths, "generated")
        }
    };
    let current = current_wallpaper_paths(backend);
    if current
        .clone()
        .is_some_and(|c| normalized_paths(c) == normalized_paths(expected))
    {
        return None;
    }
    let from = match backend.read_wallpaper() {
        Captured::Absent => "unset",
        Captured::Unreadable(_) => "unknown",
        Captured::Value(w) => match w.kind {
            WallpaperKind::Picture { .. } => "picture",
            WallpaperKind::SolidColor { .. } => "color",
            WallpaperKind::Slideshow => "slideshow",
            WallpaperKind::Spotlight => "spotlight",
            WallpaperKind::Unknown => "unknown",
        },
    };
    Some(PlannedChange {
        kind: ApplyItemKind::Wallpaper,
        key: None,
        from: from.into(),
        to: to.into(),
    })
}

fn cursor_change(
    backend: &dyn Backend,
    store: &Store,
    preset: &Preset,
    settings: &Settings,
    caps: &Capabilities,
) -> Option<PlannedChange> {
    let spec = &preset.look.cursor;
    if settings.locked.contains(&LockCategory::Cursors)
        || (caps.high_contrast && !matches!(spec, CursorSpec::Keep))
    {
        return None;
    }
    let dir = store.cursors_dir();
    let arrow = backend.read(SettingKey::CursorArrow);
    let ours = points_into(&dir, &arrow);
    let change = |from: &str, to: &str| {
        Some(PlannedChange {
            kind: ApplyItemKind::Cursors,
            key: None,
            from: from.into(),
            to: to.into(),
        })
    };
    match spec {
        CursorSpec::Keep => {
            // Veneer decides nothing; only a set it wrote earlier is taken back.
            let has_original = store
                .original_snapshot()
                .ok()
                .flatten()
                .is_some_and(|s| s.settings.keys().any(|k| k.is_cursor()));
            if ours && has_original {
                change("veneer", "original")
            } else {
                None
            }
        }
        CursorSpec::WindowsDefault => {
            let differs = cursor::windows_default_values().into_iter().any(|(k, v)| {
                let want = match v {
                    Some(v) => Captured::Value(v.normalized()),
                    None => Captured::Absent,
                };
                backend.read(k) != want
            });
            if differs {
                change(if ours { "veneer" } else { "other" }, "windows")
            } else {
                None
            }
        }
        CursorSpec::Generated { style, .. } => {
            let look = CursorLook::from_spec(spec)?;
            let own = dir.join(look.hash8());
            let same = matches!(
                &arrow,
                Captured::Value(SettingValue::Str(s) | SettingValue::ExpandStr(s))
                    if is_inside(&own, s)
            );
            if same {
                None
            } else {
                // Name the style: "veneer" on both sides would read "Veneer → Veneer".
                let to = match style {
                    CursorStyle::Classic => "cursor_classic",
                    CursorStyle::Rounded => "cursor_rounded",
                    CursorStyle::Pixel => "cursor_pixel",
                };
                change(if ours { "veneer" } else { "other" }, to)
            }
        }
    }
}

fn window_style_change(
    store: &Store,
    preset: &Preset,
    settings: &Settings,
) -> Option<PlannedChange> {
    if settings.locked.contains(&LockCategory::Windows) {
        return None;
    }
    let target = WindowStyleConfig {
        enabled: !preset.windows.is_default(),
        style: preset.windows,
        accent: preset.look.accent,
        exclude: settings.window_exclude.clone(),
    };
    let current = store.load_window_style().filter(|c| c.enabled);
    let (from, to) = match (&current, target.enabled) {
        (None, false) => return None,
        (None, true) => ("off", "on"),
        (Some(_), false) => ("on", "off"),
        (Some(c), true) if *c == target => return None,
        (Some(_), true) => ("on", "updated"),
    };
    Some(PlannedChange {
        kind: ApplyItemKind::WindowStyle,
        key: None,
        from: from.into(),
        to: to.into(),
    })
}

/// What applying `preset` with the user's "Keep mine" choices would change right now. Keys that
/// are locked or protected are left out, and so is everything that already has the target
/// value. Wallpaper, cursors and window style are one line each. Writes nothing.
pub fn plan_changes(
    backend: &mut dyn Backend,
    store: &Store,
    preset: &Preset,
    settings: &Settings,
) -> Vec<PlannedChange> {
    let caps = backend.capabilities();
    let mut out = Vec::new();
    for (key, target) in look_values(&preset.look) {
        if !LISTED.contains(&key)
            || settings.locked.contains(&key.category())
            || caps.protected.contains(&key)
        {
            continue;
        }
        let now = backend.read(key);
        if now == Captured::Value(target.clone().normalized()) {
            continue;
        }
        out.push(PlannedChange {
            kind: key.item_kind(),
            key: Some(key),
            from: token(key, &now),
            to: token(key, &Captured::Value(target)),
        });
    }
    out.extend(wallpaper_change(backend, store, preset, settings));
    out.extend(cursor_change(backend, store, preset, settings, &caps));
    out.extend(window_style_change(store, preset, settings));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::MockBackend;
    use crate::model::{CornerStyle, TaskbarAlign};
    use crate::presets::builtin;

    fn listing(dir: &Path) -> Vec<String> {
        fn walk(dir: &Path, out: &mut Vec<String>) {
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                out.push(e.path().display().to_string());
                if e.path().is_dir() {
                    walk(&e.path(), out);
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, &mut out);
        out.sort();
        out
    }

    fn setup() -> (tempfile::TempDir, Store, MockBackend) {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        (tmp, store, MockBackend::new())
    }

    /// The mock keeps the window-style config in memory; the real backend also saves it for the
    /// agent, which is where the plan reads it from.
    fn sync_window_style(backend: &MockBackend, store: &Store) {
        if let Some(cfg) = backend.window_style() {
            store.save_window_style(cfg).unwrap();
        }
    }

    fn cursor_free(mut p: Preset) -> Preset {
        p.look.cursor = CursorSpec::Keep;
        p
    }

    #[test]
    fn lists_what_differs_and_writes_nothing() {
        let (tmp, store, mut backend) = setup();
        let mut p = builtin()[0].clone();
        p.look.apps_mode = crate::model::ThemeMode::Dark;
        p.look.taskbar_align = TaskbarAlign::Left;
        let before_state = backend.state().clone();
        let before_files = listing(tmp.path());
        let changes = plan_changes(&mut backend, &store, &p, &Settings::default());
        assert!(
            changes.iter().any(|c| c.key == Some(SettingKey::AppsLight)
                && c.from == "light"
                && c.to == "dark")
        );
        assert!(
            changes.iter().any(|c| c.key == Some(SettingKey::TaskbarAl)
                && c.from == "center"
                && c.to == "left")
        );
        assert!(changes.iter().any(|c| c.kind == ApplyItemKind::Wallpaper));
        assert_eq!(backend.state(), &before_state, "the system is untouched");
        assert_eq!(listing(tmp.path()), before_files, "no file is written");
    }

    #[test]
    fn nothing_to_change_right_after_an_apply() {
        let (_tmp, store, mut backend) = setup();
        let p = builtin()[0].clone();
        let opts = ApplyOptions::default();
        apply_preset(&mut backend, &store, &p, &opts).unwrap();
        sync_window_style(&backend, &store);
        let again = plan_changes(&mut backend, &store, &p, &Settings::default());
        assert_eq!(again, Vec::new(), "{again:?}");
    }

    #[test]
    fn locked_and_protected_keys_are_left_out() {
        let (_tmp, store, mut backend) = setup();
        let mut p = cursor_free(builtin()[0].clone());
        p.look.taskbar_align = TaskbarAlign::Left;
        p.look.show_widgets = !p.look.show_widgets;
        let mut caps = backend.capabilities();
        caps.protected.insert(SettingKey::TaskbarDa);
        backend.set_capabilities(caps);
        let mut settings = Settings::default();
        settings.locked.insert(LockCategory::Wallpaper);
        let changes = plan_changes(&mut backend, &store, &p, &settings);
        assert!(changes.iter().all(|c| c.key != Some(SettingKey::TaskbarDa)));
        assert!(changes.iter().any(|c| c.key == Some(SettingKey::TaskbarAl)));
        assert!(changes.iter().all(|c| c.kind != ApplyItemKind::Wallpaper));

        settings.locked.insert(LockCategory::Taskbar);
        let changes = plan_changes(&mut backend, &store, &p, &settings);
        assert!(changes.iter().all(|c| c.key != Some(SettingKey::TaskbarAl)));
    }

    #[test]
    fn a_slideshow_is_not_replaced_unless_asked() {
        let (_tmp, store, mut backend) = setup();
        backend.set_wallpaper_kind(WallpaperKind::Slideshow);
        let p = builtin()[0].clone();
        let mut settings = Settings::default();
        let skip = plan_changes(&mut backend, &store, &p, &settings);
        assert!(skip.iter().all(|c| c.kind != ApplyItemKind::Wallpaper));
        settings.replace_slideshow = true;
        let go = plan_changes(&mut backend, &store, &p, &settings);
        let wp = go
            .iter()
            .find(|c| c.kind == ApplyItemKind::Wallpaper)
            .unwrap();
        assert_eq!(wp.from, "slideshow");
    }

    #[test]
    fn cursors_and_window_style_are_one_line_each() {
        let (_tmp, store, mut backend) = setup();
        let mut p = builtin()[0].clone();
        p.look.cursor = CursorSpec::Generated {
            style: crate::model::CursorStyle::Classic,
            fill: crate::model::Rgb(0, 0, 0),
            outline: crate::model::Rgb(255, 255, 255),
            accent: p.look.accent,
        };
        p.windows.corners = CornerStyle::Round;
        let changes = plan_changes(&mut backend, &store, &p, &Settings::default());
        let count = |k| changes.iter().filter(|c| c.kind == k).count();
        assert_eq!(count(ApplyItemKind::Cursors), 1);
        assert_eq!(count(ApplyItemKind::WindowStyle), 1);
        // The cursor line names the style, never "Veneer -> Veneer".
        let c = changes
            .iter()
            .find(|c| c.kind == ApplyItemKind::Cursors)
            .unwrap();
        assert_eq!(
            (c.from.as_str(), c.to.as_str()),
            ("other", "cursor_classic")
        );
        let w = changes
            .iter()
            .find(|c| c.kind == ApplyItemKind::WindowStyle)
            .unwrap();
        assert_eq!((w.from.as_str(), w.to.as_str()), ("off", "on"));

        // After applying, both are done.
        apply_preset(&mut backend, &store, &p, &ApplyOptions::default()).unwrap();
        sync_window_style(&backend, &store);
        let after = plan_changes(&mut backend, &store, &p, &Settings::default());
        assert_eq!(after, Vec::new(), "{after:?}");
    }

    #[test]
    fn an_accent_shows_as_hex() {
        let (_tmp, store, mut backend) = setup();
        let mut p = cursor_free(builtin()[0].clone());
        p.look.accent = crate::model::Rgb(0xFF, 0x2D, 0x55);
        let changes = plan_changes(&mut backend, &store, &p, &Settings::default());
        let c = changes
            .iter()
            .find(|c| c.key == Some(SettingKey::DwmAccentColor))
            .unwrap();
        assert_eq!(c.to, "#FF2D55");
        assert_eq!(c.from, "#0078D4");
    }
}
